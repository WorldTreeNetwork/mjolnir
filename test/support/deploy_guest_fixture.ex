defmodule Mjolnir.Test.DeployGuestFixture do
  @moduledoc """
  A temp bun-microkernel catalog for deploy tests, and a catalog module that
  reads it.

  `build!/0` writes `<root>/@base` with:

    - `bun-microkernel-1.4.5-20261205` (Bun 1.4.5, built 2026-12-05)
    - `bun-microkernel-1.4.5-20261207` (Bun 1.4.5, built 2026-12-07, the newest 1.4.5)
    - `bun-microkernel-1.5.0-20261206` (Bun 1.5.0)
    - alias `bun-microkernel` → the 1.5.0 pin
    - `ubuntu-24.04`, a Linux base with no guest.json

  `Catalog` delegates to `Mjolnir.BunMicrokernel.Catalog` with the root stored
  in the calling process (`use_root/1`), so async tests do not share state.
  """

  defmodule Catalog do
    @moduledoc false
    alias Mjolnir.BunMicrokernel.Catalog, as: Real

    def kind(base), do: Real.kind(base, root())
    def resolve(base, runtime), do: Real.resolve(base, runtime, root())
    def pins, do: Real.pins(root())
    defdelegate parse_command(cmd), to: Real
    defdelegate validate_rel(path), to: Real

    defp root, do: Process.get(:deploy_guest_fixture_root) || raise("use_root/1 first")
  end

  @cmdline "console=ttyS0 root=/dev/pmem0 rw rootfstype=ext4 rootflags=dax init=/init"

  def cmdline, do: @cmdline

  @doc "Build the catalog under a fresh temp root and return the root."
  def build! do
    root =
      Path.join(System.tmp_dir!(), "mj-deploy-guest-#{System.unique_integer([:positive])}")

    base = Path.join(root, "@base")
    File.mkdir_p!(Path.join(base, "ubuntu-24.04"))

    pin!(base, "bun-microkernel-1.4.5-20261205", "1.4.5", "2026-12-05T12:00:00Z")
    pin!(base, "bun-microkernel-1.4.5-20261207", "1.4.5", "2026-12-07T12:00:00Z")
    pin!(base, "bun-microkernel-1.5.0-20261206", "1.5.0", "2026-12-06T12:00:00Z")

    File.ln_s!("bun-microkernel-1.5.0-20261206", Path.join(base, "bun-microkernel"))

    File.ln_s!(
      "bun-microkernel-1.5.0-20261206.guest.json",
      Path.join(base, "bun-microkernel.guest.json")
    )

    root
  end

  @doc "Point `Catalog` at `root` for the calling process."
  def use_root(root), do: Process.put(:deploy_guest_fixture_root, root)

  defp pin!(base, name, version, built_at) do
    File.mkdir_p!(Path.join([base, name, "app"]))

    File.write!(
      Path.join(base, name <> ".guest.json"),
      Jason.encode!(%{
        "format" => 1,
        "kind" => "bun-microkernel",
        "pin" => name,
        "bun_version" => version,
        "cmdline" => @cmdline,
        "built_at" => built_at
      })
    )
  end
end
