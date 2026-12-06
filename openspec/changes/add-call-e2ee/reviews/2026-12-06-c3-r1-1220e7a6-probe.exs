# Run from repository root with existing dependency BEAMs, no Mix/application startup:
# elixir -pa '_build/test/lib/*/ebin' <this-file>
# Sources are frozen git-show copies of 1220e7a6 under /tmp/mj-c3-review-1220e7a6.
Application.ensure_all_started(:plug)
Application.ensure_all_started(:telemetry)
Code.require_file("/tmp/mj-c3-review-1220e7a6/lib/mjolnir/call_page.ex")
Code.require_file("/tmp/mj-c3-review-1220e7a6/lib/mjolnir/api/call_origin_plug.ex")
Application.put_env(:mjolnir, :call_origin, "https://call.example.test")
Application.put_env(:mjolnir, :call_ingress_peers, "127.0.0.1")
Application.put_env(:mjolnir, :auth, bypass_localhost: false)
Application.put_env(:mjolnir, :call_page_dir, "/tmp/mj-c3-review-no-page")
for {label, authority, proto} <- [
  {"correct origin", "call.example.test", "https"},
  {"wrong scheme", "call.example.test", "http"},
  {"wrong port", "call.example.test:4443", "https"},
  {"missing proto", "call.example.test", nil},
  {"comma proto", "call.example.test", "https,http"}
] do
  headers = [{"host", authority}] ++ if(proto, do: [{"x-forwarded-proto", proto}], else: [])
  c = Plug.Test.conn(:get, "/api/vms")
      |> Map.merge(%{host: "call.example.test", scheme: :http, port: 80,
           remote_ip: {127,0,0,1}, req_headers: headers})
  p = Mjolnir.API.CallOriginPlug.call(c, [])
  r = Mjolnir.API.Router.call(c, Mjolnir.API.Router.init([]))
  IO.inspect({label, p.halted, p.status, r.status,
    Plug.Conn.get_resp_header(r, "content-security-policy")}, label: "API boundary")
end
Application.put_env(:mjolnir, :call_ingress_peers, "127.0.0.1,invalid")
c = Plug.Test.conn(:get, "/call")
    |> Map.merge(%{host: "call.example.test", req_headers: [{"host", "call.example.test"}]})
    |> Mjolnir.API.CallOriginPlug.call([])
IO.inspect({c.halted,c.status,Plug.Conn.get_resp_header(c,"set-cookie")}, label: "invalid peer denies call")
ExUnit.start()
Code.require_file("/tmp/mj-c3-review-1220e7a6/test/mjolnir/api/call_origin_plug_test.exs")
