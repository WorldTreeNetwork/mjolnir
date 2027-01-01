defmodule Mjolnir.Deploy.Runtime do
  @moduledoc """
  Boots a release layer as a long-lived **service VM** and returns its public URL.

  `start/3` takes the release snapshot produced by `Mjolnir.Deploy.Builder` plus
  the app's run spec (`start_command` + `port`, carried on a
  `Mjolnir.Deploy.BuildPlan`) and:

    1. Spawns a service VM from the release snapshot with Iroh enabled — the app
       files are already baked into the snapshot, so nothing is copied.
    2. Waits for the VM's Iroh identity (the z32 ticket) to come up.
    3. Installs an **ad-hoc systemd unit** over vsock with `VM.exec`
       (`Environment=HOST=0.0.0.0 PORT=<port>`, `Restart=on-failure`), then
       `daemon-reload` + `enable --now`. This exec-driven unit is explicitly the
       thing gge.4 replaces with real Forge-over-vsock reconciliation.
    4. Records `{app_name → release snapshot, service vm_id, url}` in
       `Mjolnir.Deploy.Registry` and, on a redeploy, stops the previous service
       VM (cutover).
    5. Returns the gateway HTTPS URL `https://<z32>-<port>.vm.worldtree.network`.

  ## The ops seam (macOS-testable)

  Like `Mjolnir.Deploy.Builder`, all VM/Registry effects go through an injectable
  `ops` map whose defaults capture `Mjolnir.VM` / `Mjolnir.Deploy.Registry`.
  Tests pass fakes so the spawn → await-ticket → install-unit → register
  choreography (and the URL/unit text it produces) is verified without KVM.

  ## P0 scope notes

  - Each deploy boots a **fresh** Iroh identity, so the URL changes per deploy.
    Stable per-app identity (persisted Iroh key) is a later concern.
  - `ExecStart` is wrapped in `/bin/sh -lc` so a login shell picks up the
    mise-activated runtime PATH baked into the layer. Real run-state convergence
    (PATH, users, env files) is deferred to gge.4.
  """

  require Logger
  alias Mjolnir.Deploy.VolumeHandoff

  @secrets_target "mjolnir-secrets.target"
  @secrets_target_path "/etc/systemd/system/mjolnir-secrets.target"

  @default_gateway_domain "vm.worldtree.network"
  @default_workdir "/app"
  @ticket_poll_interval 500

  @typedoc "Injectable effect seam; defaults target Mjolnir.VM / Deploy.Registry."
  @type ops :: %{
          spawn: (map() -> {:ok, map()} | {:error, term()}),
          exec: (String.t(), String.t(), keyword() -> {:ok, String.t()} | {:error, term()}),
          get_ticket: (String.t() -> {:ok, String.t()} | {:error, term()}),
          registry_get: (String.t() -> {:ok, map()} | {:error, term()}),
          registry_put: (String.t(), map() -> {:ok, map()} | {:error, term()}),
          stop: (String.t() -> :ok | {:error, term()})
        }

  @typedoc "A running service."
  @type result :: %{
          app_name: String.t(),
          service_vm_id: String.t(),
          ticket: String.t(),
          url: String.t(),
          release_snapshot: String.t(),
          unit: String.t()
        }

  @doc """
  Boots `release_snapshot` as the service VM for `app_name` and returns its URL.

  `plan` is anything exposing `:start_command` and `:port` (a
  `Mjolnir.Deploy.BuildPlan` or a plain map).

  ## Options

    - `:ops` — effect-seam overrides (map); tests pass fakes.
    - `:workdir` — `WorkingDirectory` for the unit. Default `#{@default_workdir}`.
    - `:gateway_domain` — URL domain. Default from `:mjolnir, :gateway_domain`.
    - `:spawn_opts` — extra spawn options merged into the boot map.
    - `:ticket_timeout` — ms to wait for the Iroh ticket. Default `30_000`.
    - `:custom_domain` — explicitly set the app's custom domain (fqdn) for
      first-time assignment. When omitted, any `custom_domain` already recorded
      for the app is preserved across the redeploy (see `finish/9`); when given,
      it overrides the preserved value.

  Returns `{:ok, result}` (see `t:result/0`) or `{:error, reason}`. On any
  failure after the VM is up, the just-spawned VM is torn down so a failed
  deploy does not strand a VM.
  """
  @spec start(String.t(), String.t(), map(), keyword()) :: {:ok, result()} | {:error, term()}
  def start(app_name, release_snapshot, plan, opts \\ [])
      when is_binary(app_name) and is_binary(release_snapshot) do
    ops =
      default_ops()
      |> Map.merge(Map.new(Keyword.get(opts, :ops, [])))
      |> Map.put_new(
        :routes_enabled,
        Keyword.get(
          opts,
          :routes_enabled,
          Application.get_env(:mjolnir, :gateway_routes_enabled, false)
        )
      )

    workdir = Keyword.get(opts, :workdir, @default_workdir)
    domain = Keyword.get(opts, :gateway_domain, gateway_domain())
    ticket_timeout = Keyword.get(opts, :ticket_timeout, 30_000)
    spawn_opts = Keyword.get(opts, :spawn_opts, %{})
    custom_domain_opt = Keyword.get(opts, :custom_domain)
    owner_id_opt = Keyword.get(opts, :owner_id)

    port = fetch!(plan, :port)

    if guest = Keyword.get(opts, :guest) do
      start_microkernel(ops, app_name, release_snapshot, port, guest, spawn_opts, opts)
    else
      start_linux(
        ops,
        app_name,
        release_snapshot,
        plan,
        port,
        workdir,
        domain,
        ticket_timeout,
        spawn_opts,
        custom_domain_opt,
        owner_id_opt,
        opts
      )
    end
  end

  defp start_linux(
         ops,
         app_name,
         release_snapshot,
         plan,
         port,
         workdir,
         domain,
         ticket_timeout,
         spawn_opts,
         custom_domain_opt,
         owner_id_opt,
         opts
       ) do
    start_command = fetch!(plan, :start_command)
    boot = Map.merge(%{snapshot: release_snapshot, enable_iroh: true}, Map.new(spawn_opts))

    spec = Map.get(plan, :volumes) || boot[:volumes]
    boot = if spec, do: Map.put(boot, :volumes, spec), else: boot
    secrets_mode = Map.get(boot, :secrets_mode)

    unit =
      systemd_unit(app_name, start_command, port, workdir,
        secrets_mode: secrets_mode,
        volumes: spec
      )

    Logger.info("Deploy.Runtime: starting service '#{app_name}' from #{release_snapshot}")

    prev = previous_entry(ops, app_name)

    cond do
      stateful_refuses_redeploy?(prev, opts) ->
        {:error, :stateful_app_refuses_redeploy}

      true ->
        case admit(ops, app_name, prev, custom_domain_opt) do
          :ok ->
            VolumeHandoff.run(ops, app_name, prev, boot, fn ops ->
              do_start(
                ops,
                app_name,
                release_snapshot,
                port,
                boot,
                workdir,
                domain,
                ticket_timeout,
                custom_domain_opt,
                owner_id_opt,
                secrets_mode,
                unit
              )
            end)

          {:error, _} = err ->
            err
        end
    end
  end

  # --- bun-microkernel service ------------------------------------------------

  # The guest has no shell, no systemd and no Iroh: the image's /init runs Bun
  # on the entry. `VM.spawn/1` returns only once the boot agent answered and the
  # app port accepted a TCP connect, so a returned VM is ready. A readiness
  # failure returns before the registry is touched: the previous release keeps
  # serving.
  #
  # The URL is the custom domain when one is set (the gateway's local route
  # reaches `<guest_ip>:<port>`), else `http://<guest_ip>:<port>`, which only
  # this host can reach. There is no Iroh ticket to build a gateway URL from.
  defp start_microkernel(ops, app_name, release_snapshot, port, guest, spawn_opts, opts) do
    prev = previous_entry(ops, app_name)

    cond do
      stateful_refuses_redeploy?(prev, opts) ->
        {:error, :stateful_app_refuses_redeploy}

      true ->
        case admit(ops, app_name, prev, Keyword.get(opts, :custom_domain)) do
          {:error, _} = err ->
            err

          :ok ->
            boot_microkernel(ops, app_name, release_snapshot, port, guest, spawn_opts, opts)
        end
    end
  end

  defp boot_microkernel(ops, app_name, release_snapshot, port, guest, spawn_opts, opts) do
    owner_id_opt = Keyword.get(opts, :owner_id)
    image = Map.fetch!(guest, :image)
    pin = Map.fetch!(guest, :pin)

    boot =
      spawn_opts
      |> Map.new()
      |> Map.drop([:secrets, :secrets_mode, :snapshot, :enable_iroh])
      |> Map.merge(%{
        kind: :bun_microkernel,
        image_path: image.path,
        guest_pin: pin.pin,
        boot_cmdline: pin.cmdline,
        kernel_sha256: Map.get(pin, :kernel_sha256),
        entry: Map.fetch!(guest, :entry),
        port: port,
        env_source: {:deploy, owner_id_opt, Map.fetch!(guest, :app_slug), %{}}
      })

    started = monotonic_ms()

    case ops.spawn.(boot) do
      {:ok, vm} ->
        ready_ms = monotonic_ms() - started
        vm_id = vm_field(vm, :id)
        guest_ip = guest_ip(ops, vm, vm_id)

        finish_microkernel(ops, app_name, release_snapshot, vm_id, guest_ip, port, guest,
          ready_ms: ready_ms,
          custom_domain: Keyword.get(opts, :custom_domain),
          owner_id: owner_id_opt
        )

      {:error, reason} ->
        {:error, {:spawn_failed, reason}}
    end
  end

  defp finish_microkernel(ops, app_name, release_snapshot, vm_id, guest_ip, port, guest, meta) do
    prev_entry = previous_entry(ops, app_name) || %{}
    custom_domain = explicit_domain(meta[:custom_domain])
    owner_id = Mjolnir.Deploy.Owner.stamp(meta[:owner_id], Map.get(prev_entry, :owner_id))
    guest_url = "http://#{guest_ip}:#{port}"

    attrs = %{
      release_snapshot: release_snapshot,
      service_vm_id: vm_id,
      url: guest_url,
      guest_url: guest_url,
      url_from_domain: true,
      port: port,
      custom_domain: custom_domain,
      owner_id: owner_id,
      stateful: Map.get(prev_entry, :stateful, false) == true,
      guest_kind: "bun-microkernel",
      guest_pin: guest.pin.pin,
      image_digest: guest.image.digest,
      image_path: guest.image.path
    }

    case commit(ops, app_name, attrs, prev_entry, vm_id) do
      {:ok, route, written} ->
        url = Map.get(written, :url) || guest_url

        {:ok,
         %{
           app_name: app_name,
           service_vm_id: vm_id,
           ticket: nil,
           url: url,
           release_snapshot: release_snapshot,
           unit: nil,
           guest_ip: guest_ip,
           guest_pin: guest.pin.pin,
           ready_ms: meta[:ready_ms]
         }
         |> route_fields(route)}

      {:error, reason} ->
        teardown(ops, vm_id)
        {:error, reason}
    end
  end

  defp vm_field(vm, key) when is_map(vm), do: Map.get(vm, key)

  defp guest_ip(ops, vm, vm_id) do
    case Map.get(vm, :net_config) do
      %{guest_ip: ip} when is_binary(ip) -> ip
      _ -> ops.guest_ip.(vm_id)
    end
  end

  defp stateful_refuses_redeploy?(prev, opts) do
    stateful? = is_map(prev) and Map.get(prev, :stateful) == true
    force? = Keyword.get(opts, :force, false) == true
    stateful? and not force?
  end

  defp do_start(
         ops,
         app_name,
         release_snapshot,
         port,
         boot,
         workdir,
         domain,
         ticket_timeout,
         custom_domain_opt,
         owner_id_opt,
         secrets_mode,
         unit
       ) do
    case ops.spawn.(boot) do
      {:ok, vm} ->
        vm_id = Map.fetch!(vm, :id)

        ops = Map.put(ops, :volume_service, boot[:volumes] != nil)

        try do
          case secrets_gate(boot, vm) do
            :ok ->
              finish(
                ops,
                app_name,
                release_snapshot,
                vm_id,
                unit,
                workdir,
                port,
                domain,
                ticket_timeout,
                custom_domain_opt,
                owner_id_opt,
                secrets_mode
              )

            {:error, reason} ->
              # Do not leave a VM running that is one `systemctl start` away from
              # writing plaintext where an encrypted volume was supposed to be.
              teardown(ops, vm_id)
              {:error, reason}
          end
        catch
          kind, reason ->
            teardown(ops, vm_id)
            :erlang.raise(kind, reason, __STACKTRACE__)
        end

      {:error, reason} ->
        {:error, {:spawn_failed, reason}}
    end
  end

  # Refuse to start an app whose managed secrets never mounted.
  #
  # A :managed deploy hands the VM its secrets expecting them to land in a LUKS
  # volume mounted at /secrets, rendered to tmpfs at /run/mjolnir/secrets.env.
  # If the unlock failed, /secrets is an ORDINARY DIRECTORY ON THE ROOTFS — and
  # the rootfs is snapshotted into @snapshots, into every deploy release layer,
  # and into @trash on delete. Starting the app anyway risks writing plaintext
  # secrets into all of them, and the app would in any case run without the
  # configuration it was given.
  #
  # So: fail the deploy loudly at the one moment someone is watching, rather
  # than hand back a URL for a service that is either broken or leaking. The VM
  # is stopped; the operator fixes the unlock and redeploys.
  #
  # Only applies when this deploy actually asked for :managed secrets. A VM with
  # no secrets has nothing to protect and is unaffected.
  defp secrets_gate(boot, vm) do
    if Map.get(boot, :secrets_mode) == :managed do
      case Map.get(vm, :secrets_unlock_failure) do
        nil ->
          :ok

        %{reason: reason} ->
          Logger.error(
            "Deploy.Runtime: refusing to start service — managed secrets never mounted " <>
              "(#{reason}). /secrets would be plain rootfs; not writing secrets there."
          )

          {:error, {:secrets_unlock_failed, reason}}
      end
    else
      :ok
    end
  end

  defp finish(
         ops,
         app_name,
         release_snapshot,
         vm_id,
         unit,
         workdir,
         port,
         domain,
         ticket_timeout,
         custom_domain_opt,
         owner_id_opt,
         secrets_mode
       ) do
    with {:ok, ticket} <- await_ticket(ops, vm_id, ticket_timeout),
         :ok <- install_unit(ops, vm_id, app_name, unit, workdir, secrets_mode),
         :ok <- volume_ready(ops, vm_id, port) do
      url = gateway_url(ticket, port, domain)

      # Read the prior entry ONCE, before Registry.put. put rebuilds a fresh
      # Entry from `attrs`, so any omitted key is wiped — and a post-put get
      # returns the NEW service_vm_id. Cutover that re-gets after put is a
      # no-op and leaks the previous guest (hypersigil-api, 2026-08-25).
      prev_entry = previous_entry(ops, app_name)

      # An explicit domain is written as given. Otherwise the registry write
      # keeps the domain stored in the row at that moment.
      custom_domain = explicit_domain(custom_domain_opt)

      # Same preservation rule as custom_domain: an omitted owner_id is wiped,
      # and a wiped owner makes Policy.App treat the app as legacy/unowned,
      # locking its real owner out of their own redeploys (mjolnir-xuv).
      # `stamp/2` also refuses to replace a base58 XID with `localhost`
      # or a hex spelling.
      owner_id =
        Mjolnir.Deploy.Owner.stamp(owner_id_opt, Map.get(prev_entry || %{}, :owner_id))

      # `port` is recorded so the gateway local-route generator
      # (Mjolnir.Gateway.Routes) can build a backend without re-deriving it.
      attrs = %{
        release_snapshot: release_snapshot,
        service_vm_id: vm_id,
        url: url,
        port: port,
        custom_domain: custom_domain,
        owner_id: owner_id,
        stateful: Map.get(prev_entry || %{}, :stateful, false) == true
      }

      case commit(ops, app_name, attrs, prev_entry, vm_id) do
        {:ok, route, _written} ->
          {:ok,
           %{
             app_name: app_name,
             service_vm_id: vm_id,
             ticket: ticket,
             url: url,
             release_snapshot: release_snapshot,
             unit: unit
           }
           |> route_fields(route)}

        {:error, reason} ->
          teardown(ops, vm_id)
          {:error, reason}
      end
    else
      {:error, reason} ->
        # The VM came up (or partway) but a later step failed — don't strand it.
        teardown(ops, vm_id)
        {:error, reason}
    end
  end

  # Prior registry entry, or nil on first deploy. One read: custom_domain,
  # owner_id, and the previous service_vm_id all come from this.
  defp previous_entry(ops, app_name) do
    case ops.registry_get.(app_name) do
      {:ok, prev} when is_map(prev) -> prev
      _ -> nil
    end
  end

  # Stop the app's previous service VM, if any, now that the new one is registered.
  # `prev_vm_id` MUST be captured before Registry.put — a post-put get returns
  # the new id and this clause never matches.
  defp admit(ops, app_name, _prev, explicit) do
    opts = [
      registry_get: fn name -> ops.registry_get.(name) end,
      routes_enabled: ops[:routes_enabled] == true
    ]

    opts =
      if Map.has_key?(ops, :reserved_hosts),
        do: Keyword.put(opts, :reserved_hosts, ops.reserved_hosts),
        else: opts

    opts = if Map.has_key?(ops, :apexes), do: Keyword.put(opts, :apexes, ops.apexes), else: opts
    Mjolnir.Gateway.Admission.for_deploy(app_name, explicit, opts)
  end

  # A stored custom domain is published before the previous VM stops, and the
  # stop happens only for the row this write displaced. No domain means the
  # immediate cutover from before retirement existed.
  defp commit(ops, app_name, attrs, prev_entry, new_vm_id) do
    attrs = drop_blank_domain(attrs)
    attrs = if ops[:parked], do: Map.put(attrs, :expected_vm, ops.parked), else: attrs

    case ops.registry_put.(app_name, attrs) do
      {:ok, written} ->
        report = displacement_of(written, prev_entry)
        domain = stored_domain(written, report)
        log_replacement(app_name, report, new_vm_id)

        if present_domain?(domain) and ops[:routes_enabled] == true do
          port = Map.get(written, :port)

          route =
            if ops[:parked] do
              try do
                finish_routed(ops, app_name, report, domain, new_vm_id, port)
              catch
                _, _ -> :pending
              end
            else
              finish_routed(ops, app_name, report, domain, new_vm_id, port)
            end

          if ops[:parked] && route != :confirmed do
            restored = ops.registry_put.(app_name, Map.put(prev_entry, :expected_vm, new_vm_id))
            Mjolnir.Gateway.RouteReconciler.trigger()

            case restored do
              {:ok, _} -> {:error, :route_unconfirmed}
              error -> {:error, {:route_restore_failed, error}}
            end
          else
            {:ok, route, written}
          end
        else
          unless ops[:parked], do: stop_displaced(ops, app_name, report, new_vm_id)
          Mjolnir.Gateway.RouteReconciler.trigger()
          {:ok, :immediate, written}
        end

      {:error, reason} ->
        {:error, {:registry_failed, reason}}
    end
  end

  defp drop_blank_domain(attrs) do
    case Map.get(attrs, :custom_domain) do
      domain when is_binary(domain) and domain != "" -> attrs
      _ -> Map.delete(attrs, :custom_domain)
    end
  end

  defp explicit_domain(domain) when is_binary(domain) and domain != "", do: domain
  defp explicit_domain(_), do: nil

  defp displacement_of(written, prev_entry) do
    case Map.get(written, :displacement) do
      %{} = meta ->
        meta

      _ ->
        %{previous: prev_entry, named: false, count: 0, epoch: :legacy, domain: nil}
    end
  end

  defp stored_domain(written, report) do
    Map.get(report, :domain) || Map.get(written, :custom_domain)
  end

  defp log_replacement(app_name, report, new_vm_id) do
    case previous_id(report) do
      id when is_binary(id) ->
        if same_vm?(id, new_vm_id) do
          :ok
        else
          Logger.info("Deploy.Runtime: replaced '#{app_name}' service VM #{id} with #{new_vm_id}")
        end

      _ ->
        :ok
    end
  end

  defp finish_routed(ops, app_name, report, domain, new_vm_id, port) do
    ops = Map.put(ops, :note, Mjolnir.Gateway.BaseFile.activity())

    case publish_route(ops) do
      {:confirmed, body, omitted, evidence} when is_list(omitted) ->
        if domain in omitted do
          source = conflict(ops, app_name, domain, new_vm_id, port, body)
          keep_previous(ops, app_name, report, new_vm_id, "omitted", domain, source)
        else
          maybe_stop(ops, app_name, report, domain, new_vm_id, port, body, evidence)
        end

      {:confirmed, body, omitted} ->
        if domain in omitted do
          source = conflict(ops, app_name, domain, new_vm_id, port, body)
          keep_previous(ops, app_name, report, new_vm_id, "omitted", domain, source)
        else
          maybe_stop(ops, app_name, report, domain, new_vm_id, port, body, :inference)
        end

      _ ->
        keep_previous(ops, app_name, report, new_vm_id, "route", domain)
    end
  end

  defp stop_displaced(ops, app_name, report, new_vm_id) do
    cutover_previous(ops, app_name, previous_id(report), new_vm_id)
  end

  defp maybe_stop(ops, app_name, report, domain, new_vm_id, port, body, evidence) do
    prev = previous_id(report)
    new_ip = live_ip(ops, new_vm_id)

    cond do
      not is_binary(new_ip) ->
        keep_previous(ops, app_name, report, new_vm_id, "target", domain)

      not Mjolnir.Gateway.Hosts.served_alone?(
        Mjolnir.Gateway.Hosts.from_check(body),
        {domain, new_ip, port}
      ) ->
        source = conflict(ops, app_name, domain, new_vm_id, port, body)
        keep_previous(ops, app_name, report, new_vm_id, "served", domain, source)

      # Nothing was displaced. On a redeploy of the same VM the new row itself
      # names the VM, so this comes before `named`.
      not is_binary(prev) or same_vm?(prev, new_vm_id) ->
        :confirmed

      report.named ->
        keep_previous(ops, app_name, report, new_vm_id, "named", domain)

      ops[:parked] == prev ->
        :confirmed

      true ->
        # The worker reads the address of the previous VM and asks each question of it.
        decision = %{
          vm_id: prev,
          address: &state_ip/1,
          body: body,
          serves: fn prev_ip -> serves_new_only?(body, domain, new_ip, prev_ip, port) end,
          veto: fn prev_ip ->
            serving_veto?(ops, evidence, domain, new_ip, prev_ip, port)
          end,
          generation: Map.get(ops, :generation, &Mjolnir.Deploy.Registry.generation/1),
          displaced: %{count: report.count, epoch: report.epoch},
          note: ops.note
        }

        case Mjolnir.Deploy.Stop.previous(Map.merge(decision, Map.take(ops, [:at, :now, :lock]))) do
          :stopped ->
            Mjolnir.Deploy.Stop.journal(app_name, prev, :stopped)
            :confirmed

          result ->
            incomplete(app_name, prev, result, domain, nil)
        end
    end
  end

  # D9. Asked only for a socket or unchanged confirmation. Any other outcome
  # is false, and the function never raises: stop_if only catches exits.
  defp serving_veto?(_ops, :inference, _domain, _new_ip, _prev_ip, _port), do: true

  defp serving_veto?(ops, {kind, instance, generation, digest}, domain, new_ip, prev_ip, port)
       when kind in [:socket, :unchanged] and is_binary(instance) and is_integer(generation) and
              is_binary(digest) do
    if Mjolnir.Gateway.Serving.query_mode(gateway_query_opts(ops)) == :off do
      true
    else
      try do
        case Mjolnir.Gateway.Serving.ask(
               [served_alone: {domain, new_ip, port}, points_to: prev_ip],
               serving_ask_opts(ops, %{instance: instance, generation: generation, digest: digest})
             ) do
          {:ok, %{head: head, answers: answers}} ->
            case veto_word(head, answers, instance, generation, digest) do
              :ok ->
                true

              word ->
                Logger.warning("Deploy.Runtime: veto kept the previous VM (#{word})")
                false
            end

          :absent ->
            Logger.warning("Deploy.Runtime: veto kept the previous VM (absent)")
            false

          {:unavailable, word} when is_binary(word) ->
            Logger.warning("Deploy.Runtime: veto kept the previous VM (#{safe_word(word)})")
            false

          _ ->
            Logger.warning("Deploy.Runtime: veto kept the previous VM (internal)")
            false
        end
      catch
        kind, reason ->
          _ = {kind, reason}
          Logger.warning("Deploy.Runtime: veto kept the previous VM (internal)")
          false
      end
    end
  end

  # A term that is there and cannot be read is not a result without a term.
  defp serving_veto?(_ops, _evidence, _domain, _new_ip, _prev_ip, _port) do
    Logger.warning("Deploy.Runtime: veto kept the previous VM (internal)")
    false
  end

  defp gateway_query_opts(ops) do
    case Map.fetch(ops, :gateway_serving_query) do
      {:ok, value} -> [gateway_serving_query: value]
      :error -> []
    end
  end

  defp veto_word(head, answers, instance, generation, digest) do
    cond do
      head.started != head.finished -> "busy"
      head.rejected != nil -> "refused"
      head.instance != instance -> "instance"
      head.generation < generation -> "generation"
      head.generation == generation and head.digest != digest -> "digest"
      answers[:served_alone] != true -> "served"
      answers[:points_to] != false -> "points"
      true -> :ok
    end
  end

  defp safe_word(word) do
    if Mjolnir.Gateway.Serving.log_word?(word), do: word, else: "internal"
  end

  defp serving_ask_opts(ops, previous) do
    opts = [deadline_ms: 1_000, previous: previous]

    Enum.reduce([:serving, :unit_pids, :socket, :gateway_serving_query], opts, fn key, acc ->
      case Map.fetch(ops, key) do
        {:ok, value} -> Keyword.put(acc, key, value)
        :error -> acc
      end
    end)
  end

  # The file that also declares the name, when the confirmed body shows one.
  defp conflict(ops, app_name, domain, new_vm_id, port, body) do
    with ip when is_binary(ip) <- live_ip(ops, new_vm_id),
         source when is_binary(source) <-
           Mjolnir.Gateway.Hosts.rival_source(
             Mjolnir.Gateway.Hosts.from_check(body),
             {domain, ip, port}
           ) do
      Logger.warning("Deploy.Runtime: #{app_name} #{domain} is also declared in #{source}")
      source
    else
      _ -> nil
    end
  end

  defp serves_new_only?(body, domain, new_ip, prev_ip, port) do
    hosts = Mjolnir.Gateway.Hosts.from_check(body)

    Mjolnir.Gateway.Hosts.served_alone?(hosts, {domain, new_ip, port}) and
      not Mjolnir.Gateway.Hosts.points_to?(hosts, prev_ip)
  end

  # The new VM's address, read before the lock. An id is not hashed into one.
  # A missing process is unknown: the guest may still be waiting to reattach.
  defp live_ip(ops, vm_id) do
    read = Map.get(ops, :vm_state, &Mjolnir.VM.get/1)

    case read.(vm_id) do
      {:ok, %{net_config: %{guest_ip: ip}}} -> normalize_ip(ip) || :unknown
      _ -> :unknown
    end
  rescue
    _ -> :unknown
  catch
    _, _ -> :unknown
  end

  defp state_ip(%{net_config: %{guest_ip: ip}}), do: normalize_ip(ip)
  defp state_ip(_), do: nil

  defp normalize_ip(ip) when is_binary(ip), do: Mjolnir.Gateway.Hosts.address_text(ip)
  defp normalize_ip(_), do: nil

  # Kept before a worker was started. Nothing is said of a previous VM when the
  # write displaced none, or this same one.
  defp keep_previous(_ops, app_name, report, new_vm_id, word, domain, source \\ nil) do
    id = previous_id(report)

    if is_nil(id) or same_vm?(id, new_vm_id) do
      :pending
    else
      incomplete(app_name, id, {:kept, word}, domain, source)
    end
  end

  defp incomplete(app_name, id, result, domain, source) do
    Mjolnir.Deploy.Stop.journal(app_name, id, result)
    {:pending, id, result, unconfirmed_line(id, result, domain, source)}
  end

  defp unconfirmed_line(id, result, domain, source) do
    check = "Check that no route or app still uses it before mj kill #{id}."

    line =
      case result do
        {:kept, word} ->
          "#{kept_line(id, word, domain)} #{check} " <>
            "Until then both versions can run, including scheduled jobs against a shared database."

        {:unknown, word} ->
          "the route is confirmed; a stop may have been sent to previous VM #{id}, and it " <>
            "was not seen to end cleanly (#{word}). It may have ended, may be ending or may " <>
            "still be running: see mj info #{id}. #{check}"
      end

    if source, do: line <> " A conflicting declaration is in #{source}.", else: line
  end

  defp kept_line(id, "route", _domain),
    do: "the route is not confirmed; previous VM #{id} may still be running."

  defp kept_line(id, word, domain) when word in ~w(omitted target served) do
    "the publication is confirmed, but #{domain} is not verified at the new VM; " <>
      "previous VM #{id} may still be running."
  end

  defp kept_line(id, word, _domain) do
    "the route is confirmed; previous VM #{id} was not stopped (#{word}) " <>
      "and may still be running."
  end

  defp same_vm?(a, b) when is_binary(a) and is_binary(b) do
    Mjolnir.VmId.storage_id(a) == Mjolnir.VmId.storage_id(b)
  end

  defp same_vm?(_, _), do: false

  defp previous_id(report) do
    case Map.get(report, :previous) do
      %{service_vm_id: id} when is_binary(id) -> id
      _ -> nil
    end
  end

  defp present_domain?(domain) when is_binary(domain) and domain != "", do: true
  defp present_domain?(_), do: false

  defp present_inherited(entry) do
    domain = Map.get(entry, :custom_domain)
    if present_domain?(domain), do: domain, else: nil
  end

  defp publish_route(ops) do
    fun = Map.get(ops, :publish, &Mjolnir.Gateway.RouteReconciler.publish/0)

    try do
      case fun.() do
        {:ok, :confirmed, body, omitted, evidence}
        when is_map(body) and is_list(omitted) and is_tuple(evidence) ->
          {:confirmed, body, omitted, evidence}

        {:ok, :confirmed, body, omitted} when is_map(body) and is_list(omitted) ->
          {:confirmed, body, omitted}

        {:ok, :confirmed, body} when is_map(body) ->
          {:confirmed, body, []}

        {:ok, {:confirmed, body}} when is_map(body) ->
          {:confirmed, body, []}

        {:ok, :confirmed} ->
          {:confirmed, %{"hosts" => []}, []}

        _ ->
          :pending
      end
    catch
      :exit, _ -> :pending
    end
  end

  defp route_fields(result, {:pending, id, {kind, word}, line}) do
    Map.merge(result, %{
      route: "pending",
      route_detail: line,
      previous_vm: Atom.to_string(kind),
      previous_vm_id: id,
      previous_vm_reason: word
    })
  end

  defp route_fields(result, :pending) do
    Map.merge(result, %{
      route: "pending",
      route_detail: "the route is not confirmed"
    })
  end

  defp route_fields(result, _), do: result

  defp cutover_previous(ops, app_name, prev_vm_id, new_vm_id)
       when is_binary(prev_vm_id) and is_binary(new_vm_id) and prev_vm_id != new_vm_id do
    if same_vm?(prev_vm_id, new_vm_id) do
      :ok
    else
      do_cutover(ops, app_name, prev_vm_id)
    end
  end

  defp cutover_previous(_ops, _app_name, _prev_vm_id, _new_vm_id), do: :ok

  defp do_cutover(ops, app_name, prev_vm_id) do
    Logger.info("Deploy.Runtime: cutting over '#{app_name}', stopping previous VM #{prev_vm_id}")

    case ops.stop.(prev_vm_id) do
      :ok ->
        :ok

      {:error, reason} ->
        Logger.warning("Deploy.Runtime: cutover stop of #{prev_vm_id} failed: #{inspect(reason)}")
    end
  end

  # --- ticket readiness ------------------------------------------------------

  defp await_ticket(ops, vm_id, timeout) do
    deadline = monotonic_ms() + timeout
    do_await_ticket(ops, vm_id, deadline)
  end

  defp do_await_ticket(ops, vm_id, deadline) do
    case ops.get_ticket.(vm_id) do
      {:ok, ticket} when is_binary(ticket) ->
        {:ok, ticket}

      {:error, :not_ready} ->
        if monotonic_ms() >= deadline do
          {:error, :ticket_timeout}
        else
          Process.sleep(@ticket_poll_interval)
          do_await_ticket(ops, vm_id, deadline)
        end

      {:error, reason} ->
        {:error, {:ticket_error, reason}}
    end
  end

  # --- systemd unit installation --------------------------------------------

  defp volume_unit(nil), do: ""

  defp volume_unit(spec) do
    """
    ExecStartPre=/bin/sh -ec '#{Mjolnir.Volumes.mount_command(spec)}'
    ExecStartPre=/bin/mkdir -p /scratch/cache /scratch/tmp /scratch/downloads /scratch/venvs /scratch/duckdb
    Environment=TMPDIR=/scratch/tmp XDG_CACHE_HOME=/scratch/cache UV_PROJECT_ENVIRONMENT=/scratch/venvs/project UV_CACHE_DIR=/scratch/cache/uv PIP_CACHE_DIR=/scratch/cache/pip PYTHONPYCACHEPREFIX=/scratch/cache/python
    """
  end

  defp volume_ready(%{volume_service: true} = ops, id, port) do
    case ops.exec.(
           id,
           "timeout 20 bash -c 'until : > /dev/tcp/127.0.0.1/#{port}; do sleep 0.2; done'",
           timeout: 25000
         ) do
      {:ok, _} -> :ok
      {:error, reason} -> {:error, {:volume_service_unready, reason}}
    end
  end

  defp volume_ready(_, _, _), do: :ok

  defp install_unit(ops, vm_id, app_name, unit, workdir, secrets_mode) do
    unit_path = "/etc/systemd/system/#{unit_name(app_name)}"
    # Materialize the WorkingDirectory first: a missing dir is a hard
    # pre-ExecStart CHDIR failure (status=200), not a warning. A quoted heredoc
    # then writes the unit verbatim (no shell expansion of $PORT etc.).
    write_cmd =
      target_prelude(secrets_mode) <>
        "mkdir -p #{workdir} && cat > #{unit_path} <<'MJOLNIR_UNIT'\n#{unit}\nMJOLNIR_UNIT"

    activate_cmd = "systemctl daemon-reload && systemctl enable --now #{unit_name(app_name)}"

    with {:ok, _} <- ops.exec.(vm_id, write_cmd, []),
         {:ok, _} <- ops.exec.(vm_id, activate_cmd, []) do
      :ok
    else
      {:error, reason} -> {:error, {:unit_install_failed, reason}}
    end
  end

  # `systemctl enable` needs the target to exist before it will link a unit into
  # it, and the guest agent only writes the target during an unlock — so a VM
  # running an agent that predates that code would fail the enable. Write it
  # here too and the deploy stops depending on agent vintage. Idempotent: the
  # body is fixed, so re-writing it is a no-op.
  defp target_prelude(:managed) do
    "cat > #{@secrets_target_path} <<'MJOLNIR_TARGET'\n#{secrets_target_unit()}MJOLNIR_TARGET\n"
  end

  defp target_prelude(_), do: ""

  defp teardown(ops, vm_id) do
    if ops[:volume_service] do
      case ops.disarm.(vm_id) do
        :ok ->
          :ok

        error ->
          Logger.error("volume candidate #{vm_id} could not be disarmed: #{inspect(error)}")
      end
    end

    case ops.stop.(vm_id) do
      :ok ->
        :ok

      {:error, reason} ->
        Logger.warning("Deploy.Runtime: teardown of #{vm_id} failed: #{inspect(reason)}")
    end
  end

  # --- pure helpers (exported for unit tests) --------------------------------

  @doc """
  Renders the ad-hoc systemd unit for a service.

  `ExecStart` runs the app's `start_command` through `/bin/sh -lc` so a login
  shell resolves the mise-managed runtime baked into the layer.

  Pass `secrets_mode: :managed` to gate the unit on the secrets volume actually
  being mounted — see `secrets_condition/1`.
  """
  @spec systemd_unit(String.t(), String.t(), pos_integer(), String.t(), keyword()) :: String.t()
  def systemd_unit(app_name, start_command, port, workdir \\ @default_workdir, opts \\ []) do
    """
    [Unit]
    Description=Mjolnir deploy: #{app_name}
    After=network-online.target
    Wants=network-online.target
    #{secrets_unit_lines(opts[:secrets_mode])}
    [Service]
    Type=simple
    WorkingDirectory=#{workdir}
    Environment=HOST=0.0.0.0
    Environment=PORT=#{port}
    #{volume_unit(opts[:volumes])}ExecStart=/bin/sh -lc '#{escape_single_quotes(start_command)}'
    Restart=on-failure
    RestartSec=2

    [Install]
    WantedBy=#{wanted_by(opts[:secrets_mode])}
    """
  end

  @doc """
  The systemd target a service is installed into.

  A `:managed` service is wanted by `#{@secrets_target}` rather than
  `multi-user.target`. That is the whole restart fix: the host does not deliver
  the LUKS passphrase until well after the guest has booted, so systemd reaches
  `multi-user.target` long before `/secrets` exists. A unit wanted by
  `multi-user.target` and gated on the mount would be evaluated once, at boot,
  skipped, and never reconsidered — conditions are checked when the job runs,
  and nothing re-queues a skipped job.

  Wanted by `#{@secrets_target}` instead, the unit simply has no boot-time job.
  It waits until the guest agent starts that target, which it does only after
  the volume is mounted and the env rendered.
  """
  @spec wanted_by(atom() | nil) :: String.t()
  def wanted_by(:managed), do: @secrets_target
  def wanted_by(_), do: "multi-user.target"

  # `[Unit]` lines that exist only for a :managed service. `After=` orders the
  # app behind the target; the condition is defense in depth for the path the
  # ordering does not cover — an operator running `systemctl start app` by hand
  # while the volume is closed.
  defp secrets_unit_lines(:managed) do
    "After=#{@secrets_target}\n" <> secrets_condition(:managed)
  end

  defp secrets_unit_lines(_), do: ""

  @doc """
  Body of the `#{@secrets_target}` unit.

  Deliberately inert: no `[Install]` section, so nothing pulls it in at boot. It
  exists purely as something for gated units to hang off and for the guest agent
  to start once secrets are up.

  Also written by the guest agent (`secrets.rs`, `ensure_secrets_target_unit`)
  so neither side depends on the other's vintage — a VM whose agent predates
  this still gets a target from the deploy. Two lines, so the duplication cannot
  meaningfully drift; keep them in step.
  """
  @spec secrets_target_unit() :: String.t()
  def secrets_target_unit do
    "[Unit]\nDescription=Mjolnir managed secrets are mounted\n"
  end

  # Refuse to run the service unless /secrets is a REAL mount.
  #
  # `Deploy.Runtime.start/4` already refuses to deploy when the unlock fails at
  # spawn time, but that only covers the deploy. This covers every restart
  # afterwards — a reboot, a resume, `systemctl start`, an operator poking at
  # it. Without it, the first restart after a failed unlock starts the app with
  # /secrets as a plain directory on the rootfs, and the rootfs is captured by
  # @snapshots, by release layers and by @trash.
  #
  # A CONDITION, not a dependency. `RequiresMountsFor=` would be the wrong tool:
  # nothing here creates a systemd .mount unit for /secrets (the guest agent
  # mounts it directly), so systemd would order against a unit that never
  # appears and hang. A failed condition is not a failure either — systemd skips
  # the unit, says so in the journal, and `Restart=on-failure` does not loop.
  #
  # The trade is deliberate: after a failed unlock the service stays down until
  # someone fixes the volume and starts it. Down and explicable beats up and
  # writing plaintext into every future snapshot.
  @doc false
  @spec secrets_condition(atom() | nil) :: String.t()
  def secrets_condition(:managed), do: "ConditionPathIsMountPoint=/secrets\n"
  def secrets_condition(_), do: ""

  @doc """
  Builds the gateway URL `https://<ticket>-<port>.<domain>`.
  """
  @spec gateway_url(String.t(), pos_integer(), String.t()) :: String.t()
  def gateway_url(ticket, port, domain \\ nil) do
    "https://#{ticket}-#{port}.#{domain || gateway_domain()}"
  end

  @doc "The sanitized systemd unit filename for an app (`<slug>.service`)."
  @spec unit_name(String.t()) :: String.t()
  def unit_name(app_name) do
    slug =
      app_name
      |> String.downcase()
      |> String.replace(~r/[^a-z0-9_-]/, "-")
      |> String.trim("-")

    slug = if slug == "", do: "app", else: slug
    "#{slug}.service"
  end

  # --- internals -------------------------------------------------------------

  # Embed a value inside a single-quoted shell string: close, escaped-quote, reopen.
  defp escape_single_quotes(s), do: String.replace(s, "'", "'\\''")

  defp fetch!(plan, key) when is_map(plan) do
    case Map.fetch(plan, key) do
      {:ok, v} -> v
      :error -> raise ArgumentError, "Deploy.Runtime: plan is missing #{inspect(key)}"
    end
  end

  defp gateway_domain do
    Application.get_env(:mjolnir, :gateway_domain, @default_gateway_domain)
  end

  defp monotonic_ms, do: System.monotonic_time(:millisecond)

  defp default_ops do
    %{
      record: &Mjolnir.StateStore.get/1,
      park: &Mjolnir.VM.park_for_handoff/3,
      disarm: &VolumeHandoff.disarm/1,
      recover: &VolumeHandoff.recover/2,
      retire: &VolumeHandoff.retire/1,
      exclusive: &VolumeHandoff.exclusive?/2,
      spawn: &Mjolnir.VM.spawn/1,
      exec: &Mjolnir.VM.exec/3,
      get_ticket: &Mjolnir.Deploy.Ticket.get/1,
      registry_get: &Mjolnir.Deploy.Registry.get/1,
      registry_put: &Mjolnir.Deploy.Registry.put/2,
      stop: &Mjolnir.VM.stop/1,
      guest_ip: &Mjolnir.Network.allocate_ip/1
    }
  end
end
