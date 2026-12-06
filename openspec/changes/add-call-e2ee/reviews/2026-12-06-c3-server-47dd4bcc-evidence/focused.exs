# Existing dependency BEAMs, current small modules in memory; no Mix or application boot.
Application.ensure_all_started(:bandit)
Application.put_env(:mjolnir, :call_page_runtime_dir_allowed, true)
Code.compiler_options(ignore_module_conflict: true)
for f <- ["lib/mjolnir/call_page.ex", "lib/mjolnir/call_page/bound.ex", "lib/mjolnir/api/call_origin_plug.ex", "lib/mjolnir/call_ingress/config.ex", "lib/mjolnir/call_ingress/custody.ex", "lib/mjolnir/call_ingress/plug.ex", "lib/mjolnir/call_ingress.ex", "test/support/call_page_fixture.ex"] do
  Code.compile_file(f)
end
ExUnit.start(seed: 4700)
for f <- ["test/mjolnir/call_page_headers_test.exs", "test/mjolnir/call_page_bound_test.exs", "test/mjolnir/call_page_wire_parity_test.exs", "test/mjolnir/api/call_origin_plug_test.exs", "test/mjolnir/call_ingress_test.exs"] do
 Code.require_file(f)
end
