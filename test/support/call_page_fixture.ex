defmodule Mjolnir.CallPageFixture do
  @moduledoc false
  # A finalized call page directory (manifest, shell, header policy, two assets) for tests that
  # need CallPage.page/0 to load. Same shape as Mjolnir.API.CallOriginPlugTest's fixture.

  @build "0123456789abcdef0123"
  def build, do: @build
  def boot, do: "export const SENTINEL_BOOT = 1;\n"

  def write!(dir) do
    adir = Path.join([dir, "assets", @build])
    File.mkdir_p!(adir)

    shell =
      ~s(<!doctype html><meta name="mjolnir-call-relays" content="__MJOLNIR_CALL_RELAYS__"><script type="module" src="/call/assets/#{@build}/boot.js"></script>)

    worklet = "registerProcessor('x', class {});\n"

    hjson =
      Jason.encode!(%{
        "schema" => "mjolnir-call-headers/1",
        "common" => %{
          "Content-Security-Policy" =>
            "default-src 'none'; script-src 'self'; connect-src {relays}; frame-ancestors 'none'",
          "Referrer-Policy" => "no-referrer",
          "X-Content-Type-Options" => "nosniff"
        },
        "shell" => %{"Cache-Control" => "no-store"},
        "asset" => %{"Cache-Control" => "public, max-age=31536000, immutable"}
      })

    File.write!(Path.join(dir, "index.html"), shell)
    File.write!(Path.join(dir, "security-headers.json"), hjson)
    File.write!(Path.join(adir, "boot.js"), boot())
    File.write!(Path.join(adir, "capture-worklet.js"), worklet)

    entry = fn b ->
      %{"sha256" => Base.encode16(:crypto.hash(:sha256, b), case: :lower), "size" => byte_size(b)}
    end

    manifest = %{
      "schema" => "mjolnir-call-manifest/1",
      "build_id" => @build,
      "shell" => entry.(shell),
      "headers" => entry.(hjson),
      "assets" => [
        Map.merge(entry.(boot()), %{"name" => "boot.js", "type" => "text/javascript"}),
        Map.merge(entry.(worklet), %{"name" => "capture-worklet.js", "type" => "text/javascript"})
      ]
    }

    File.write!(Path.join(dir, "manifest.json"), Jason.encode!(manifest))
    shell
  end
end
