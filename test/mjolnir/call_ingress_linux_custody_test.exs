defmodule Mjolnir.CallIngressLinuxCustodyTest do
  # add-call-e2ee C3, runtime packet R2 (proposal-2026-12-07-c3-runtime-packet.md): Linux
  # distinct-identity custody of the call ingress listener.
  #
  # Opt-in only (`:linux_custody`, excluded by test_helper). Run by scripts/c3/r2-linux-custody.sh,
  # which provides the environment below. The controller (this BEAM) is root; the gateway and an
  # unrelated principal are NUMERIC uid/gid credentials applied per subprocess with
  #   setpriv --reuid=U --regid=G --clear-groups -- python3 -I scripts/c3/uds-probe.py …
  # No account is created or removed, no host service is touched, and everything lives under the
  # runner's temporary R2_BASE tree, so the checks hit the real filesystem permission model.
  #
  # The accepted macOS suite (call_ingress_test.exs) is NOT run as root here: its
  # "permission setup failure" control deliberately fails when no gid is refused, which is always
  # the case for root. That is the control proving its premise, not a product failure.
  use ExUnit.Case, async: false
  import Bitwise

  alias Mjolnir.CallIngress
  alias Mjolnir.CallIngress.{Config, Custody}
  alias Mjolnir.CallPage
  alias Mjolnir.CallPageFixture, as: Fixture

  @moduletag :linux_custody
  @host "call.example.test"
  @relays "https://relay-a.example.test:443"

  defp env!(k),
    do: System.get_env(k) || flunk("R2: #{k} is required (run scripts/c3/r2-linux-custody.sh)")

  defp int!(k), do: String.to_integer(env!(k))

  setup_all do
    {uid, 0} = System.cmd("id", ["-u"])
    assert String.trim(uid) == "0", "R2 runs as root (controller identity); got uid #{uid}"
    assert :os.type() == {:unix, :linux}

    ids = %{
      gw: {int!("R2_GW_UID"), int!("R2_GW_GID")},
      other: {int!("R2_OTHER_UID"), int!("R2_OTHER_GID")}
    }

    {gw_u, gw_g} = ids.gw
    {o_u, o_g} = ids.other

    assert Enum.uniq([0, gw_u, o_u]) |> length() == 3 and
             Enum.uniq([0, gw_g, o_g]) |> length() == 3,
           "R2 needs three distinct uids and gids (root, gateway, other)"

    base = env!("R2_BASE")
    st = File.lstat!(base)

    assert {st.type, st.uid, st.mode &&& 0o7777} == {:directory, 0, 0o755},
           "R2_BASE must be root 0755"

    {:ok,
     ids: ids,
     base: base,
     setpriv: env!("R2_SETPRIV"),
     python: env!("R2_PYTHON"),
     probe: env!("R2_PROBE")}
  end

  setup %{base: base} do
    root = Path.join(base, "t#{System.unique_integer([:positive])}")
    File.mkdir!(root)
    File.chmod!(root, 0o755)
    page = Path.join(root, "page")
    shell = Fixture.write!(page)
    saved = Map.new([:call_page_dir, :call_relays], &{&1, Application.get_env(:mjolnir, &1)})
    Application.put_env(:mjolnir, :call_page_dir, page)
    Application.put_env(:mjolnir, :call_relays, @relays)
    CallPage.forget(page)

    on_exit(fn ->
      CallPage.forget(page)
      File.rm_rf(root)

      Enum.each(saved, fn
        {k, nil} -> Application.delete_env(:mjolnir, k)
        {k, v} -> Application.put_env(:mjolnir, k, v)
      end)
    end)

    {:ok, root: root, shell: String.replace(shell, "__MJOLNIR_CALL_RELAYS__", @relays)}
  end

  defp cfg(root, gid) do
    dir = Path.join(root, "d")

    %Config{
      path: Path.join(dir, "c.sock"),
      dir: dir,
      owner: 0,
      group: gid,
      host: @host,
      port: 443
    }
  end

  # One probe as {uid, gid} with no supplementary groups, bounded by `timeout`.
  defp probe(ctx, {uid, gid}, args) do
    {out, rc} =
      System.cmd(
        "timeout",
        [
          "-k",
          "2",
          "10",
          ctx.setpriv,
          "--reuid=#{uid}",
          "--regid=#{gid}",
          "--clear-groups",
          "--",
          ctx.python,
          "-I",
          ctx.probe | args
        ],
        stderr_to_stdout: true
      )

    assert rc == 0, "probe rc=#{rc}: #{out}"
    out |> String.trim() |> String.split("\n") |> List.last() |> Jason.decode!()
  end

  defp lmode(p), do: File.lstat!(p).mode &&& 0o7777

  # ── positive controls: the probe and the identities are what they claim ─────────────────────

  test "controls: setpriv applies exactly the numeric credentials with no supplementary groups",
       ctx do
    for {u, g} <- [ctx.ids.gw, ctx.ids.other] do
      assert %{"ok" => true, "uid" => ^u, "euid" => ^u, "gid" => ^g, "egid" => ^g, "groups" => []} =
               probe(ctx, {u, g}, ["whoami"])
    end
  end

  test "controls: root reaches the sealed socket; the gateway uid reaches an OPEN control socket",
       %{root: root} = ctx do
    {_, gw_g} = ctx.ids.gw
    c = cfg(root, gw_g)
    start_supervised!({CallIngress, c})

    assert %{"ok" => true, "status" => "HTTP/1.1 200 OK"} =
             probe(ctx, {0, 0}, ["get", c.path, @host, "/call"])

    # A deliberately world-reachable socket: proves the gateway credentials CAN connect when the
    # filesystem allows it, so the denials below are permission results, not probe failures.
    open = Path.join(root, "open")
    File.mkdir!(open)
    File.chmod!(open, 0o755)
    sock = Path.join(open, "o.sock")
    {:ok, l} = :gen_tcp.listen(0, [:binary, ifaddr: {:local, sock}, active: false, packet: :raw])
    File.chmod!(sock, 0o666)

    server =
      Task.async(fn ->
        {:ok, a} = :gen_tcp.accept(l, 5000)
        {:ok, _} = :gen_tcp.recv(a, 0, 5000)
        :gen_tcp.send(a, "HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n")
        :gen_tcp.close(a)
      end)

    assert %{"ok" => true, "status" => "HTTP/1.1 204 No Content"} =
             probe(ctx, ctx.ids.gw, ["get", sock, @host, "/x"])

    Task.await(server)
    :gen_tcp.close(l)
  end

  # ── sealed custody with real distinct identities ─────────────────────────────────────────────

  test "sealed: dir root:gateway 0750, socket root:gateway 0660; the gateway uid gets the page, and the plug still denies other hosts",
       %{root: root, shell: shell} = ctx do
    {_, gw_g} = ctx.ids.gw
    c = cfg(root, gw_g)
    start_supervised!({CallIngress, c})
    d = File.lstat!(c.dir)
    s = File.lstat!(c.path)
    assert {d.type, d.uid, d.gid, lmode(c.dir)} == {:directory, 0, gw_g, 0o750}
    assert {s.type, s.uid, s.gid, s.mode &&& 0o777} == {:other, 0, gw_g, 0o660}

    assert %{"ok" => true, "status" => "HTTP/1.1 200 OK", "body_len" => n} =
             probe(ctx, ctx.ids.gw, ["get", c.path, @host, "/call"])

    assert n == byte_size(shell)

    assert %{"ok" => true, "status" => "HTTP/1.1 404 Not Found"} =
             probe(ctx, ctx.ids.gw, ["get", c.path, "api.example.test", "/call"])
  end

  test "the unrelated principal cannot traverse the directory or connect", %{root: root} = ctx do
    {_, gw_g} = ctx.ids.gw
    c = cfg(root, gw_g)
    start_supervised!({CallIngress, c})

    assert %{"ok" => false, "errno" => "EACCES"} =
             probe(ctx, ctx.ids.other, ["get", c.path, @host, "/call"])

    assert %{"ok" => false, "errno" => "EACCES"} = probe(ctx, ctx.ids.other, ["stat", c.path])
  end

  test "the gateway uid can connect but cannot create, unlink or rename inside the directory",
       %{root: root} = ctx do
    {_, gw_g} = ctx.ids.gw
    c = cfg(root, gw_g)
    start_supervised!({CallIngress, c})
    inode = File.lstat!(c.path).inode
    assert %{"ok" => false, "errno" => "EACCES"} = probe(ctx, ctx.ids.gw, ["create", c.dir])
    assert %{"ok" => false, "errno" => "EACCES"} = probe(ctx, ctx.ids.gw, ["unlink", c.path])
    assert %{"ok" => false, "errno" => "EACCES"} = probe(ctx, ctx.ids.gw, ["rename", c.path])
    assert File.lstat!(c.path).inode == inode
    assert File.ls!(c.dir) == ["c.sock"]
  end

  test "before seal the locked directory admits nobody but root", %{root: root} = ctx do
    {_, gw_g} = ctx.ids.gw
    c = cfg(root, gw_g)
    assert :ok = Custody.prepare(c)
    assert lmode(c.dir) == 0o700
    assert %{"ok" => false, "errno" => "EACCES"} = probe(ctx, ctx.ids.gw, ["stat", c.path])
    assert %{"ok" => false, "errno" => "EACCES"} = probe(ctx, ctx.ids.gw, ["create", c.dir])
  end

  test "a socket at the path owned by the gateway uid is foreign: start fails, entry untouched",
       %{root: root} = ctx do
    {gw_u, gw_g} = ctx.ids.gw
    c = cfg(root, gw_g)
    File.mkdir!(c.dir)
    File.chmod!(c.dir, 0o700)
    {:ok, l} = :gen_tcp.listen(0, [:binary, ifaddr: {:local, c.path}, active: false])
    :gen_tcp.close(l)
    :ok = File.chown(c.path, gw_u)
    before = File.lstat!(c.path)
    assert {:error, _} = start_supervised({CallIngress, c})
    after_ = File.lstat!(c.path)
    assert {after_.inode, after_.uid} == {before.inode, gw_u}
  end

  test "ancestors controlled by the gateway identity fail closed", %{root: root} = ctx do
    {gw_u, gw_g} = ctx.ids.gw

    # (a) an ancestor owned by the gateway uid (neither root nor the listener owner)
    a = Path.join(root, "owned-by-gw")
    File.mkdir!(a)
    File.chmod!(a, 0o755)
    :ok = File.chown(a, gw_u)
    ca = %Config{cfg(a, gw_g) | dir: Path.join(a, "d"), path: Path.join([a, "d", "c.sock"])}
    assert {:error, _} = start_supervised({CallIngress, ca}, id: :a)
    refute File.exists?(ca.dir)

    # (b) a root-owned ancestor that the gateway GROUP can write (not sticky)
    b = Path.join(root, "gw-writable")
    File.mkdir!(b)
    :ok = File.chgrp(b, gw_g)
    File.chmod!(b, 0o775)
    cb = %Config{cfg(b, gw_g) | dir: Path.join(b, "d"), path: Path.join([b, "d", "c.sock"])}
    assert {:error, _} = start_supervised({CallIngress, cb}, id: :b)
    refute File.exists?(cb.dir)
  end

  test "shutdown removes only the sealed inode", %{root: root} = ctx do
    {_, gw_g} = ctx.ids.gw
    c = cfg(root, gw_g)
    start_supervised!({CallIngress, c})
    assert File.exists?(c.path)
    :ok = stop_supervised(CallIngress)
    refute File.exists?(c.path)
  end
end
