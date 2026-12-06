Application.ensure_all_started(:plug)
Application.ensure_all_started(:telemetry)

Code.require_file("lib/mjolnir/call_page.ex")
Code.require_file("lib/mjolnir/api/call_origin_plug.ex")
Application.put_env(:mjolnir, :call_page_dir, Path.expand("priv/call"))
Application.put_env(:mjolnir, :call_origin, "https://call.example.test")
for {scheme, port} <- [{:http, 80}, {:https, 4443}, {:https, 443}] do
 c = Plug.Test.conn(:get, "/call") |> Map.merge(%{host: "call.example.test", scheme: scheme, port: port}) |> Mjolnir.API.CallOriginPlug.call([])
 IO.puts("origin #{scheme}:#{port} => #{c.status}")
end
IO.inspect(Mjolnir.CallPage.parse_origin("https://call.example.test:99999"), label: "invalid port")
Application.put_env(:mjolnir, :call_page_dir, "/tmp/c3-review/missing")
c = Plug.Test.conn(:get, "/call") |> Map.put(:host, "call.example.test") |> Mjolnir.API.CallOriginPlug.call([])
IO.inspect({c.status, Plug.Conn.get_resp_header(c,"content-security-policy")}, label: "enabled missing page")
ExUnit.start()
Code.require_file("test/mjolnir/api/call_origin_plug_test.exs")
