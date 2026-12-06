Application.ensure_all_started(:bandit)
Code.compiler_options(ignore_module_conflict: true)
Code.compile_file("lib/mjolnir/call_ingress/custody.ex")
Code.compile_file("lib/mjolnir/call_ingress.ex")
base = Path.join(System.tmp_dir!(), "probe")
File.mkdir!(base)
File.chmod!(base, 0o700)
try do
  p = Path.join(base, "sibling")
  File.write!(p, "")
  st = File.lstat!(p)
  IO.inspect({System.version(), :erlang.system_info(:otp_release), st.uid, st.gid}, label: "identity")
  Enum.each([0, 1, 29], fn g ->
    before = File.lstat!(p).gid
    result = File.chgrp(p, g)
    IO.inspect({g, before, result, File.lstat!(p).gid}, label: "chgrp")
  end)
  cfg = struct!(Mjolnir.CallIngress.Config, dir: Path.join(base, "d"), path: Path.join(base, "d/c.sock"), owner: st.uid, group: 1, host: "call.example.test", port: 443)
  Process.flag(:trap_exit, true)
  result = Mjolnir.CallIngress.start_link(cfg)
  IO.inspect(result, label: "start")
  {:error, {:shutdown, {:failed_to_start_child, :seal, {:call_ingress_custody, {:chgrp, :eperm}}}}} = result
  IO.inspect(File.lstat!(cfg.dir).mode, label: "directory mode decimal")
  true = Bitwise.band(File.lstat!(cfg.dir).mode, 0o7777) == 0o700
  connect = :gen_tcp.connect({:local, cfg.path}, 0, [:binary, active: false], 500)
  IO.inspect(connect, label: "connect after failed start")
  {:error, _} = connect
  IO.inspect(File.lstat(cfg.path), label: "socket after failed start")
after
  File.rm_rf!(base)
  IO.inspect(File.exists?(base), label: "base exists after cleanup")
end
