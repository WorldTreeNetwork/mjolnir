defmodule Mjolnir.Network do
  @moduledoc """
  TAP interface management for VM networking.

  Uses flat /32 routing: each VM gets a single IP, host adds a route via TAP.
  Host provides NAT via iptables MASQUERADE.

  Default range: 10.200.0.0/10 (~4 million VMs)

  ## Architecture

      ┌─────────────────────────────────────────────────────────────┐
      │                         HOST                                 │
      │                                                             │
      │   IP forwarding enabled                                     │
      │   iptables MASQUERADE for 10.200.0.0/10                     │
      │                                                             │
      │   ┌─────────┐     ┌─────────┐     ┌─────────┐              │
      │   │ tap-1   │     │ tap-2   │     │ tap-N   │              │
      │   │ (no IP) │     │ (no IP) │     │ (no IP) │              │
      │   └────┬────┘     └────┬────┘     └────┬────┘              │
      │        │               │               │                    │
      │   route: 10.200.0.2/32 10.200.0.3/32  10.200.X.Y/32        │
      │        via tap-1       via tap-2       via tap-N            │
      └─────────────────────────────────────────────────────────────┘
               │               │               │
          ┌────┴────┐     ┌────┴────┐     ┌────┴────┐
          │ VM 1    │     │ VM 2    │     │ VM N    │
          │10.200.  │     │10.200.  │     │10.200.  │
          │  0.2/32 │     │  0.3/32 │     │  X.Y/32 │
          │ p2p link│     │ p2p link│     │ p2p link│
          └─────────┘     └─────────┘     └─────────┘
  """

  require Logger

  @default_subnet "10.200.0.0/10"

  @type net_config :: %{
          tap_name: String.t(),
          guest_ip: String.t(),
          guest_mac: String.t()
        }

  @doc """
  Create and configure a TAP interface for a VM.

  1. Creates TAP device (no IP on host side)
  2. Allocates guest IP from pool
  3. Adds /32 route to guest via TAP
  4. Returns config for the hypervisor + guest agent

  Returns `{:ok, %{tap_name: String.t(), guest_ip: String.t(), guest_mac: String.t()}}`
  """
  @spec create_tap(String.t()) :: {:ok, net_config()} | {:error, term()}
  def create_tap(vm_id) do
    tap_name = tap_name(vm_id)
    guest_ip = allocate_ip(vm_id)
    guest_mac = generate_mac(vm_id)

    with :ok <- acquire_tap(tap_name),
         :ok <- configure_owned_tap(tap_name, fn -> add_route(guest_ip, tap_name) end) do
      {:ok, %{tap_name: tap_name, guest_ip: guest_ip, guest_mac: guest_mac}}
    end
  end

  defp acquire_tap(name) do
    if Mjolnir.Network.TapPool.checkout(name) do
      :ok
    else
      with :ok <- create_tap_device(name) do
        configure_owned_tap(name, fn ->
          with :ok <- bring_tap_up(name), do: enable_proxy_arp(name)
        end)
      end
    end
  end

  # Only the caller that created or renamed the link may roll it back.
  # Removing that link also removes routes attached to it.
  defp configure_owned_tap(name, configure) do
    case configure.() do
      :ok ->
        :ok

      {:error, _} = error ->
        discard_tap(name)
        error
    end
  end

  @doc false
  def prepare_idle_tap(staging, idle) do
    with :ok <- create_tap_device(staging) do
      configure_owned_tap(staging, fn ->
        with :ok <- enable_proxy_arp(staging),
             do: run_cmd("ip", ["link", "set", "dev", staging, "name", idle])
      end)
    end
  end

  @doc false
  def claim_idle_tap(idle, name),
    do: run_cmd("ip", ["link", "set", "dev", idle, "name", name, "up"])

  @doc false
  def discard_tap(name), do: run_cmd("ip", ["link", "del", "dev", name])

  @doc "Read the existing TAP route during live adoption; never changes networking."
  def recover_tap(vm_id) do
    tap = tap_name(vm_id)

    case System.cmd("ip", ["-j", "-4", "route", "show", "dev", tap], stderr_to_stdout: true) do
      {json, 0} ->
        with {:ok, routes} <- Jason.decode(json), do: recover_tap(vm_id, routes)

      _ ->
        {:error, :tap_route_unavailable}
    end
  rescue
    _ -> {:error, :tap_route_unavailable}
  end

  @doc false
  def recover_tap(vm_id, routes) when is_list(routes) do
    addresses =
      for %{"dst" => dst} <- routes,
          ip = String.replace_suffix(dst, "/32", ""),
          {:ok, {10, second, _, _}} = parsed <- [:inet.parse_ipv4_address(String.to_charlist(ip))],
          second >= 192,
          second <= 255,
          not reserved_host_ip?(ip),
          do: {ip, parsed}

    case Enum.uniq(addresses) do
      [{ip, _}] ->
        {:ok, %{tap_name: tap_name(vm_id), guest_ip: ip, guest_mac: generate_mac(vm_id)}}

      _ ->
        {:error, :ambiguous_or_missing_tap_route}
    end
  end

  @doc """
  Idempotent host-side TAP repair.

  Assumes the TAP device itself still exists (i.e. the case we recover from
  is admin-down or a wiped /32 route, not a fully deleted TAP — that would
  require re-attaching to cloud-hypervisor and is a deeper recovery).

  Brings the TAP up, re-enables proxy_arp, and ensures the /32 route to the
  guest is present via `ip route replace` (which is the idempotent form of
  `ip route add`).
  """
  @spec repair_tap(net_config()) :: :ok | {:error, term()}
  def repair_tap(%{tap_name: tap_name, guest_ip: guest_ip}) do
    with :ok <- bring_tap_up(tap_name),
         :ok <- enable_proxy_arp(tap_name),
         :ok <- replace_route(guest_ip, tap_name) do
      :ok
    end
  end

  @doc """
  Delete a TAP interface and remove its route.
  """
  @spec delete_tap(String.t(), String.t()) :: :ok
  def delete_tap(tap_name, guest_ip) do
    # Remove route first (may fail if tap is already gone, that's fine)
    _ = run_cmd("ip", ["route", "del", "#{guest_ip}/32", "dev", tap_name])

    # Delete TAP device
    case run_cmd("ip", ["link", "del", tap_name]) do
      :ok ->
        Logger.debug("Deleted TAP #{tap_name}")
        :ok

      {:error, _} ->
        # Probably already gone
        :ok
    end
  end

  @doc """
  Generate a deterministic MAC address from VM ID.
  Format: 02:FC:00:xx:xx:xx (locally administered)

  The first byte 02 indicates:
  - Bit 0 = 0: unicast
  - Bit 1 = 1: locally administered (not globally unique)
  """
  @spec generate_mac(String.t()) :: String.t()
  def generate_mac(vm_id) do
    # Hash the VM ID and take 3 bytes for the last 3 octets
    <<b1, b2, b3, _rest::binary>> = :crypto.hash(:sha256, vm_id)

    # Format: 02:FC:00:xx:xx:xx
    "02:FC:00:#{hex(b1)}:#{hex(b2)}:#{hex(b3)}"
  end

  @doc """
  Allocate an IP address for a VM based on its ID.
  Uses consistent hashing to map VM ID to IP in configured range.
  Returns guest_ip as string (e.g., "10.200.45.123")

  The 10.200.0.0/10 range spans:
  - 10.192.0.0 to 10.255.255.255 (4,194,304 addresses)

  We skip .0 and .255 in the last octet to avoid broadcast confusion.
  """
  @spec allocate_ip(String.t()) :: String.t()
  def allocate_ip(vm_id) do
    allocate_ip(vm_id, 0)
  end

  defp allocate_ip(vm_id, n) when n < 32 do
    ip = hash_to_ip(vm_id, n)

    if reserved_host_ip?(ip) do
      allocate_ip(vm_id, n + 1)
    else
      ip
    end
  end

  defp allocate_ip(_vm_id, _n) do
    raise "unable to allocate a guest IP outside reserved host addresses"
  end

  @doc """
  Host-from-guest addresses that must never be handed to a VM.

  Default is `:host_api_ip` (`10.200.0.1`). Tenant Postgres binds this.
  """
  @spec reserved_host_ips() :: [String.t()]
  def reserved_host_ips do
    [Application.get_env(:mjolnir, :host_api_ip, "10.200.0.1")]
  end

  @spec reserved_host_ip?(String.t()) :: boolean()
  def reserved_host_ip?(ip), do: ip in reserved_host_ips()

  @doc """
  True if `ip` is assigned on a local interface (`:inet.getifaddrs/0`).
  """
  @spec ip_assigned?(String.t()) :: boolean()
  def ip_assigned?(ip) when is_binary(ip) do
    case :inet.getifaddrs() do
      {:ok, ifs} ->
        Enum.any?(ifs, fn {_name, opts} ->
          Enum.any?(opts, fn
            {:addr, addr} -> to_string(:inet.ntoa(addr)) == ip
            _ -> false
          end)
        end)

      _ ->
        false
    end
  end

  @doc """
  Assign `:host_api_ip` on a dummy interface (Linux). Idempotent.

  Prefer dummy over `lo` so TAP/`/32`/proxy-ARP guests can ARP the host
  address. Missing `ip` is `{:error, :no_ip_cmd}`.
  """
  @spec ensure_host_api_addr() :: :ok | {:error, term()}
  def ensure_host_api_addr do
    ip = Application.get_env(:mjolnir, :host_api_ip, "10.200.0.1")
    if ip_assigned?(ip), do: :ok, else: add_dummy_addr(ip)
  end

  defp add_dummy_addr(ip) do
    case System.find_executable("ip") do
      nil ->
        {:error, :no_ip_cmd}

      ip_bin ->
        _ =
          System.cmd(ip_bin, ["link", "add", "dummy-mjolnir", "type", "dummy"],
            stderr_to_stdout: true
          )

        _ = System.cmd(ip_bin, ["link", "set", "dummy-mjolnir", "up"], stderr_to_stdout: true)

        case System.cmd(ip_bin, ["addr", "add", "#{ip}/32", "dev", "dummy-mjolnir"],
               stderr_to_stdout: true
             ) do
          {_, 0} ->
            :ok

          {out, _} ->
            if ip_assigned?(ip) or String.contains?(out, "File exists") do
              :ok
            else
              {:error, {:ip_addr_add_failed, String.trim(out)}}
            end
        end
    end
  end

  defp hash_to_ip(vm_id, n) do
    material = if n == 0, do: vm_id, else: vm_id <> ":r#{n}"
    <<hash::unsigned-32, _rest::binary>> = :crypto.hash(:sha256, material)

    base = 10 * 256 * 256 * 256 + 192 * 256 * 256
    range_size = 64 * 256 * 256

    offset = rem(hash, range_size)
    ip_int = base + offset

    o1 = div(ip_int, 256 * 256 * 256)
    o2 = rem(div(ip_int, 256 * 256), 256)
    o3 = rem(div(ip_int, 256), 256)
    o4 = rem(ip_int, 256)

    o4 =
      cond do
        o4 == 0 -> 1
        o4 == 255 -> 254
        true -> o4
      end

    "#{o1}.#{o2}.#{o3}.#{o4}"
  end

  @doc """
  Generate TAP device name from VM ID.

  Format: `<prefix>{first 8 chars of vm_id}`, prefix from `:tap_prefix`
  (default `"mj-"`).

  The prefix is configurable because TAP devices are host-global while
  everything else Cleanup reaps is namespaced by `socket_dir` / `btrfs_root`.
  A second BEAM on the same host — the test one — must be able to tell its
  own interfaces from another BEAM's, or its startup sweep will delete a
  running VM's TAP and cut its networking (mjolnir-0ut). Interface names are
  capped at 15 chars by the kernel: 3 + 8 leaves room, but a long prefix
  would silently truncate and collide.
  """
  @spec tap_name(String.t()) :: String.t()
  def tap_name(vm_id) do
    "#{tap_prefix()}#{short_id(vm_id)}"
  end

  @doc """
  Prefix identifying TAP devices this BEAM owns. See `tap_name/1`.
  """
  @spec tap_prefix() :: String.t()
  def tap_prefix do
    Application.get_env(:mjolnir, :tap_prefix, "mj-")
  end

  @doc """
  Get the configured VM network range.
  Default: "10.200.0.0/10"
  """
  @spec network_range() :: String.t()
  def network_range do
    Application.get_env(:mjolnir, :vm_network, [])
    |> Keyword.get(:subnet, @default_subnet)
  end

  @doc """
  Is a MASQUERADE rule for the VM subnet present in iptables nat POSTROUTING?

  The kernel canonicalizes `10.200.0.0/10` to `10.192.0.0/10` on display, so
  we accept either form. Returns `false` on any iptables failure rather than
  raising — the caller decides how to react.
  """
  @spec nat_rule_present?(String.t()) :: boolean()
  def nat_rule_present?(subnet \\ network_range()) do
    case System.cmd("sudo", ["-n", "iptables", "-t", "nat", "-S", "POSTROUTING"],
           stderr_to_stdout: true
         ) do
      {out, 0} ->
        canonical = canonical_subnet(subnet)

        out
        |> String.split("\n", trim: true)
        |> Enum.any?(fn line ->
          String.contains?(line, "-j MASQUERADE") and
            (String.contains?(line, " #{subnet} ") or String.contains?(line, " #{canonical} "))
        end)

      _ ->
        false
    end
  end

  @doc """
  Drop guest-to-guest forwarding.

  Traffic from the VM subnet to the VM subnet is FORWARD (each guest is a
  /32 via the host). Traffic to the host sidecar address is delivered
  locally, but an ACCEPT for that address is installed first in case a
  future route treats it as FORWARD. Returns the iptables argument lists
  so tests can pin the order without touching the live firewall.
  """
  @spec guest_isolation_specs(String.t(), String.t()) :: [[String.t()]]
  def guest_isolation_specs(subnet \\ network_range(), host_ip \\ nil) do
    canonical = canonical_subnet(subnet)
    host_ip = host_ip || Application.get_env(:mjolnir, :host_api_ip, "10.200.0.1")

    [
      ["-s", canonical, "-d", "#{host_ip}/32", "-j", "ACCEPT"],
      ["-s", canonical, "-d", canonical, "-j", "DROP"]
    ]
  end

  @doc """
  Install `guest_isolation_specs/2` at the head of FORWARD.

  Idempotent: a rule that is already present is not inserted again.
  The DROP is inserted first, then the host ACCEPT is inserted at
  position 1, so the ACCEPT stays in front of the DROP.
  """
  @spec ensure_guest_isolation() :: :ok | {:error, term()}
  def ensure_guest_isolation do
    specs = guest_isolation_specs()

    Enum.reduce_while(Enum.reverse(specs), :ok, fn spec, :ok ->
      case ensure_forward_rule(spec) do
        :ok -> {:cont, :ok}
        {:error, _} = err -> {:halt, err}
      end
    end)
  end

  defp ensure_forward_rule(spec) do
    check = ["-C", "FORWARD" | spec]

    case System.cmd("iptables", check, stderr_to_stdout: true) do
      {_, 0} ->
        :ok

      _ ->
        case System.cmd("iptables", ["-I", "FORWARD", "1" | spec], stderr_to_stdout: true) do
          {_, 0} -> :ok
          {out, code} -> {:error, {:iptables_failed, code, String.trim(out)}}
        end
    end
  end

  @doc """
  Ensure the VM-subnet MASQUERADE rule is installed and active.

  If ufw manages the firewall, reload it — our rule lives in
  `/etc/ufw/before.rules` (per `scripts/bootstrap-host-ubuntu.sh`), so reload
  re-applies it. If ufw is not active, install the rule directly via
  iptables. Idempotent.
  """
  @spec ensure_nat(keyword()) :: :ok | {:error, term()}
  def ensure_nat(opts \\ []) do
    subnet = Keyword.get(opts, :subnet, network_range())

    if nat_rule_present?(subnet) do
      :ok
    else
      install_nat_rule(subnet)
    end
  end

  defp install_nat_rule(subnet) do
    cond do
      ufw_active?() ->
        Logger.warning("NAT rule missing for #{subnet}; running `ufw reload`")

        case System.cmd("sudo", ["-n", "ufw", "reload"], stderr_to_stdout: true) do
          {_, 0} ->
            if nat_rule_present?(subnet) do
              :ok
            else
              {:error, {:ufw_reload_did_not_restore_rule, subnet}}
            end

          {out, code} ->
            {:error, {:ufw_reload_failed, code, String.trim(out)}}
        end

      true ->
        iface = external_iface()
        Logger.warning("NAT rule missing for #{subnet}; adding via iptables (egress: #{iface})")

        args = ["-t", "nat", "-A", "POSTROUTING", "-s", subnet, "-o", iface, "-j", "MASQUERADE"]

        case System.cmd("sudo", ["-n", "iptables" | args], stderr_to_stdout: true) do
          {_, 0} -> :ok
          {out, code} -> {:error, {:iptables_failed, code, String.trim(out)}}
        end
    end
  end

  defp ufw_active? do
    case System.cmd("ufw", ["status"], stderr_to_stdout: true) do
      {out, 0} -> String.contains?(out, "Status: active")
      _ -> false
    end
  end

  defp external_iface do
    case default_route_iface() do
      {:ok, dev} -> dev
      _ -> "eth0"
    end
  end

  @doc """
  Interface of the IPv4 default route, the host's egress and public side.

  Published ports use this when `:published_port_interface` is unset. No
  default route is an error here, not a guessed name.
  """
  @spec default_route_iface() :: {:ok, String.t()} | {:error, :no_default_route}
  def default_route_iface do
    case System.cmd("ip", ["route", "show", "default"], stderr_to_stdout: true) do
      {out, 0} -> parse_default_route(out)
      _ -> {:error, :no_default_route}
    end
  rescue
    _ -> {:error, :no_default_route}
  end

  @doc false
  def parse_default_route(out) when is_binary(out) do
    # "default via 45.76.76.1 dev enp1s0 proto static" → enp1s0
    case Regex.run(~r/\bdev\s+(\S+)/, out) do
      [_, dev] -> {:ok, dev}
      _ -> {:error, :no_default_route}
    end
  end

  # Normalize 10.200.0.0/10 → 10.192.0.0/10 (kernel display form for /10 masks).
  defp canonical_subnet(subnet) do
    case String.split(subnet, "/") do
      [base, "10"] ->
        case String.split(base, ".") do
          [a, b, c, d] ->
            # For /10, mask zeros out the last 6 bits of the second octet.
            b_int = String.to_integer(b)
            masked = Bitwise.band(b_int, 0b11000000)
            "#{a}.#{masked}.#{c}.#{d}/10"

          _ ->
            subnet
        end

      _ ->
        subnet
    end
  end

  # Private helpers

  defp short_id(vm_id), do: String.slice(vm_id, 0, 8)

  defp hex(byte), do: String.downcase(Base.encode16(<<byte>>))

  @doc "Pure, flow-scoped IPv4 rules for the LAN share (never the blob-door)."
  def lan_files_rules(interface, address, publish_port, tap, guest, http_port) do
    valid_ip = fn value ->
      case :inet.parse_ipv4_address(String.to_charlist(value)) do
        {:ok, {a, _, _, _}} when a != 0 and a != 127 -> true
        _ -> false
      end
    end

    unless valid_ip.(address) and valid_ip.(guest) and
             is_integer(publish_port) and publish_port in 1..65535 and publish_port != 7222 and
             is_integer(http_port) and http_port in 1..65535 and http_port != 7222 and
             is_binary(interface) and interface != "" and is_binary(tap) and tap != "" do
      raise ArgumentError,
            "LAN files requires explicit IPv4 addresses, interfaces and non-door ports"
    end

    port = Integer.to_string(publish_port)
    target_port = Integer.to_string(http_port)
    tag = ["-m", "comment", "--comment", "mjolnir-lan-files"]
    original = ["--ctorigdst", address, "--ctorigdstport", port]

    # Install permission before DNAT; remove DNAT first on teardown.
    [
      {"filter", "FORWARD",
       [
         "-i",
         interface,
         "-o",
         tap,
         "-p",
         "tcp",
         "-d",
         guest,
         "--dport",
         target_port,
         "-m",
         "conntrack",
         "--ctstate",
         "NEW,ESTABLISHED",
         "--ctdir",
         "ORIGINAL"
       ] ++
         original ++ tag ++ ["-j", "ACCEPT"]},
      {"filter", "FORWARD",
       [
         "-i",
         tap,
         "-o",
         interface,
         "-p",
         "tcp",
         "-s",
         guest,
         "--sport",
         target_port,
         "-m",
         "conntrack",
         "--ctstate",
         "ESTABLISHED",
         "--ctdir",
         "REPLY"
       ] ++
         original ++ tag ++ ["-j", "ACCEPT"]},
      {"nat", "PREROUTING",
       ["-i", interface, "-d", address <> "/32", "-p", "tcp", "--dport", port] ++
         tag ++ ["-j", "DNAT", "--to-destination", guest <> ":" <> target_port]}
    ]
  end

  @doc """
  Pure IPv4 rules that publish UDP `host_port`s of one VM (kernel DNAT).

  `ports` is a list of `%{host_port: h, guest_port: g}`. A datagram that
  arrives on `interface` for `address:h` goes to `guest:g`. The two FORWARD
  accepts are scoped to that flow with conntrack, so nothing else reaches
  the guest. Every rule carries `tag` as its comment; teardown and Cleanup
  find rules by it.

  Order is permission before DNAT. Remove in reverse.
  """
  @spec published_port_rules(String.t(), String.t(), String.t(), String.t(), String.t(), [map()]) ::
          [{String.t(), String.t(), [String.t()]}]
  def published_port_rules(tag, interface, address, tap, guest, ports) do
    valid_ip = fn value ->
      is_binary(value) and
        match?(
          {:ok, {a, _, _, _}} when a != 0 and a != 127,
          :inet.parse_ipv4_address(String.to_charlist(value))
        )
    end

    valid_port = fn port -> is_integer(port) and port in 1..65535 end

    unless valid_ip.(address) and valid_ip.(guest) and
             is_binary(tag) and tag != "" and not String.contains?(tag, [" ", "\"", "'"]) and
             is_binary(interface) and interface != "" and is_binary(tap) and tap != "" and
             is_list(ports) and
             Enum.all?(ports, fn port ->
               is_map(port) and valid_port.(port[:host_port]) and valid_port.(port[:guest_port])
             end) do
      raise ArgumentError,
            "published ports require IPv4 addresses, interfaces, a tag and ports in 1..65535"
    end

    comment = ["-m", "comment", "--comment", tag]

    accepts =
      Enum.flat_map(ports, fn %{host_port: host_port, guest_port: guest_port} ->
        port = Integer.to_string(host_port)
        target_port = Integer.to_string(guest_port)
        original = ["--ctorigdst", address, "--ctorigdstport", port]

        [
          {"filter", "FORWARD",
           ["-i", interface, "-o", tap, "-p", "udp", "-d", guest, "--dport", target_port] ++
             ["-m", "conntrack", "--ctstate", "NEW,ESTABLISHED", "--ctdir", "ORIGINAL"] ++
             original ++ comment ++ ["-j", "ACCEPT"]},
          {"filter", "FORWARD",
           ["-i", tap, "-o", interface, "-p", "udp", "-s", guest, "--sport", target_port] ++
             ["-m", "conntrack", "--ctstate", "ESTABLISHED", "--ctdir", "REPLY"] ++
             original ++ comment ++ ["-j", "ACCEPT"]}
        ]
      end)

    dnats =
      Enum.map(ports, fn %{host_port: host_port, guest_port: guest_port} ->
        {"nat", "PREROUTING",
         ["-i", interface, "-d", address <> "/32", "-p", "udp", "--dport", "#{host_port}"] ++
           comment ++ ["-j", "DNAT", "--to-destination", "#{guest}:#{guest_port}"]}
      end)

    accepts ++ dnats
  end

  defp create_tap_device(tap_name) do
    run_cmd("ip", ["tuntap", "add", tap_name, "mode", "tap"])
  end

  defp bring_tap_up(tap_name) do
    run_cmd("ip", ["link", "set", tap_name, "up"])
  end

  defp enable_proxy_arp(tap_name) do
    # Proxy ARP makes the host respond to ARP requests for any IP on behalf of the guest
    # Required for point-to-point /32 routing where guest ARPs for destination directly
    path = "/proc/sys/net/ipv4/conf/#{tap_name}/proxy_arp"
    File.write(path, "1")
  end

  defp add_route(guest_ip, tap_name) do
    run_cmd("ip", ["route", "add", "#{guest_ip}/32", "dev", tap_name])
  end

  # Idempotent version — kernel treats it as "add if missing, update if present".
  defp replace_route(guest_ip, tap_name) do
    run_cmd("ip", ["route", "replace", "#{guest_ip}/32", "dev", tap_name])
  end

  defp run_cmd(cmd, args) do
    # The production controller runs as root. Starting sudo for each netlink
    # operation dominated TAP setup on the development host.
    {bin, argv} =
      if effective_root?() do
        {cmd, args}
      else
        {"sudo", ["-n", cmd | args]}
      end

    case System.cmd(bin, argv, stderr_to_stdout: true) do
      {_output, 0} ->
        :ok

      {output, code} ->
        {:error, {:cmd_failed, cmd, args, code, output}}
    end
  end

  defp effective_root? do
    with {:ok, status} <- File.read("/proc/self/status") do
      Regex.match?(~r/^Uid:\s+\d+\s+0\s/m, status)
    else
      _ -> false
    end
  end
end
