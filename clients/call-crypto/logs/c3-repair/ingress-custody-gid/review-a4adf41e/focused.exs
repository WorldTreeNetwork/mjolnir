# Isolated review runner: existing dependency beams, source loaded in memory; no app boot.
Application.ensure_all_started(:bandit)
Application.put_env(:mjolnir, :call_page_runtime_dir_allowed, true)
Code.compiler_options(ignore_module_conflict: true)
mode = System.fetch_env!("REVIEW_MODE")
custody = File.read!("lib/mjolnir/call_ingress/custody.ex")
if mode == "mutant" do
  custody
  |> String.replace("st.uid == c.owner and st.gid == c.group and", "st.uid == c.owner and")
  |> String.replace("with :ok <- tag(File.chown(p, uid), :chown), do: tag(File.chgrp(p, gid), :chgrp)", "_ = File.chown(p, uid); _ = File.chgrp(p, gid); :ok")
  |> Code.compile_string("review-C1-custody.ex")
else
  Code.compile_string(custody, "lib/mjolnir/call_ingress/custody.ex")
end
Code.compile_file("lib/mjolnir/call_ingress.ex")
ExUnit.start(seed: 0, exclude: [:test], include: [:review_focus])
source = if mode == "old" do
  {s, 0} = System.cmd("git", ["show", "a4adf41e^:test/mjolnir/call_ingress_test.exs"])
  s
else
  File.read!("test/mjolnir/call_ingress_test.exs")
end
source
|> String.replace("  test \"permission setup failure", "  @tag :review_focus\n  test \"permission setup failure")
|> Code.compile_string("review-#{mode}-ingress.exs")
