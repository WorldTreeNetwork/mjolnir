defmodule Mjolnir.Deploy.RuntimeGuestTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Deploy.Runtime

  @plan %{start_command: "bun dist/server.js", port: 3000}
  @owner "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi"
  @kernel_sha String.duplicate("a", 64)
  @guest %{
    pin: %{
      pin: "bun-microkernel-1.4.5-20261207",
      cmdline: "console=ttyS0 init=/init",
      kernel_sha256: @kernel_sha
    },
    entry: "dist/server.js",
    image: %{path: "/images/d1.ext4", digest: "d1", size: 1, entry: "dist/server.js", files: []},
    app_slug: "deploy-hello"
  }

  defp ops(agent, opts) do
    spawn_result =
      Keyword.get(
        opts,
        :spawn_result,
        {:ok, %{id: "svc-new", net_config: %{guest_ip: "10.9.8.7"}}}
      )

    prev = Keyword.get(opts, :prev)
    {:ok, box} = Agent.start_link(fn -> if prev, do: {:ok, prev}, else: {:error, :not_found} end)
    record = fn ev -> Agent.update(agent, &[ev | &1]) end

    %{
      spawn: fn boot ->
        record.({:spawn, boot})
        spawn_result
      end,
      exec: fn vm, cmd, _ ->
        record.({:exec, vm, cmd})
        {:ok, ""}
      end,
      get_ticket: fn vm ->
        record.({:get_ticket, vm})
        {:error, :not_ready}
      end,
      registry_get: fn _ -> Agent.get(box, & &1) end,
      registry_put: fn app, attrs ->
        record.({:registry_put, app, attrs})

        written =
          case Agent.get(box, & &1) do
            {:ok, prev} -> apply_stored_url(attrs, prev)
            _ -> apply_stored_url(attrs, nil)
          end

        Agent.update(box, fn _ -> {:ok, written} end)
        {:ok, written}
      end,
      stop: fn vm ->
        record.({:stop, vm})
        :ok
      end,
      guest_ip: fn vm -> "10.0.0.#{byte_size(vm)}" end
    }
  end

  defp events(agent), do: agent |> Agent.get(& &1) |> Enum.reverse()

  # Same rule as Deploy.Registry: a missing domain key keeps the row, and a
  # microkernel URL is the domain that write stored.
  defp apply_stored_url(attrs, prev) do
    domain =
      if Map.has_key?(attrs, :custom_domain),
        do: Map.get(attrs, :custom_domain),
        else: prev && Map.get(prev, :custom_domain)

    url =
      cond do
        Map.get(attrs, :url_from_domain) == true and is_binary(domain) and domain != "" ->
          "https://#{domain}"

        Map.get(attrs, :url_from_domain) == true ->
          Map.get(attrs, :guest_url) || Map.get(attrs, :url)

        true ->
          Map.get(attrs, :url)
      end

    attrs
    |> Map.put(:url, url)
    |> Map.put(:custom_domain, domain)
    |> Map.drop([:url_from_domain, :guest_url])
  end

  setup do
    {:ok, agent} = start_supervised({Agent, fn -> [] end})
    {:ok, agent: agent}
  end

  defp start(agent, opts \\ []) do
    {ops_opts, rest} = Keyword.split(opts, [:spawn_result, :prev])

    Runtime.start(
      "deploy-hello",
      "deploy-rel",
      @plan,
      [
        ops: ops(agent, ops_opts),
        guest: @guest,
        owner_id: @owner,
        spawn_opts: %{memory_mb: 128, owner_id: @owner}
      ] ++ rest
    )
  end

  test "spawns kind bun_microkernel with the image, pin, entry, port and env source",
       %{agent: agent} do
    assert {:ok, result} = start(agent)
    [{:spawn, boot}] = Enum.filter(events(agent), &match?({:spawn, _}, &1))

    assert boot == %{
             kind: :bun_microkernel,
             image_path: "/images/d1.ext4",
             guest_pin: "bun-microkernel-1.4.5-20261207",
             kernel_sha256: @kernel_sha,
             boot_cmdline: "console=ttyS0 init=/init",
             entry: "dist/server.js",
             port: 3000,
             memory_mb: 128,
             owner_id: @owner,
             env_source: {:deploy, @owner, "deploy-hello", %{}}
           }

    assert is_integer(result.ready_ms)
    assert result.url == "http://10.9.8.7:3000"
    assert result.guest_pin == "bun-microkernel-1.4.5-20261207"
  end

  test "no ticket wait, no exec, no unit for a microkernel guest", %{agent: agent} do
    assert {:ok, _} = start(agent)
    refute Enum.any?(events(agent), &match?({:exec, _, _}, &1))
    refute Enum.any?(events(agent), &match?({:get_ticket, _}, &1))
  end

  test "Linux-only spawn keys never reach the microkernel boot", %{agent: agent} do
    assert {:ok, _} =
             Runtime.start("deploy-hello", "deploy-rel", @plan,
               ops: ops(agent, []),
               guest: @guest,
               spawn_opts: %{memory_mb: 128, secrets_mode: :managed, secrets: %{"A" => "b"}}
             )

    [{:spawn, boot}] = Enum.filter(events(agent), &match?({:spawn, _}, &1))
    refute Map.has_key?(boot, :secrets)
    refute Map.has_key?(boot, :secrets_mode)
    refute Map.has_key?(boot, :snapshot)
    refute Map.has_key?(boot, :enable_iroh)
  end

  test "the release records the pin and image, then cuts over", %{agent: agent} do
    assert {:ok, _} = start(agent, prev: %{service_vm_id: "svc-old", custom_domain: nil})

    [{:registry_put, "deploy-hello", attrs}] =
      Enum.filter(events(agent), &match?({:registry_put, _, _}, &1))

    assert attrs.guest_kind == "bun-microkernel"
    assert attrs.guest_pin == "bun-microkernel-1.4.5-20261207"
    assert attrs.image_digest == "d1"
    assert attrs.image_path == "/images/d1.ext4"
    assert attrs.release_snapshot == "deploy-rel"
    assert attrs.service_vm_id == "svc-new"
    assert attrs.port == 3000
    assert {:stop, "svc-old"} in events(agent)
  end

  test "a custom domain is the URL, preserved across redeploys", %{agent: agent} do
    assert {:ok, %{url: "https://hello.example.org"}} =
             start(agent, prev: %{service_vm_id: "svc-old", custom_domain: "hello.example.org"})
  end

  test "guest_ip falls back to the allocator when the VM map has no net_config",
       %{agent: agent} do
    assert {:ok, %{url: "http://10.0.0.7:3000"}} =
             start(agent, spawn_result: {:ok, %{id: "svc-new"}})
  end

  test "a readiness failure leaves the registry and the previous VM alone", %{agent: agent} do
    reason = {:not_ready, :boot_timeout, %{vm_id: "v", serial_tail: "x", exit_code: nil}}

    assert {:error, {:spawn_failed, ^reason}} =
             start(agent, spawn_result: {:error, reason}, prev: %{service_vm_id: "svc-old"})

    refute Enum.any?(events(agent), &match?({:registry_put, _, _}, &1))
    refute Enum.any?(events(agent), &match?({:stop, _}, &1))
  end

  test "a stateful app still refuses redeploy without force", %{agent: agent} do
    assert {:error, :stateful_app_refuses_redeploy} =
             start(agent, prev: %{service_vm_id: "svc-old", stateful: true})

    refute Enum.any?(events(agent), &match?({:spawn, _}, &1))
  end
end
