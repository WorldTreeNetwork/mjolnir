defmodule Mjolnir.CallPageBoundTest do
  # C3 server review R2/R3: compile-bound page bytes and the startup requirement.
  # Compiles throwaway modules from temp fixture directories; mutates app env, so not async.
  use ExUnit.Case, async: false

  alias Mjolnir.CallPage
  alias Mjolnir.CallPageFixture, as: Fixture

  setup do
    base = Path.join(System.tmp_dir!(), "call-bound-#{System.unique_integer([:positive])}")
    File.mkdir_p!(base)
    keys = [:call_origin, :call_tls_ingress_socket, :call_page_dir, :call_relays]
    saved = Map.new(keys, &{&1, Application.get_env(:mjolnir, &1)})

    on_exit(fn ->
      File.rm_rf!(base)

      Enum.each(saved, fn {k, v} ->
        if v == nil,
          do: Application.delete_env(:mjolnir, k),
          else: Application.put_env(:mjolnir, k, v)
      end)
    end)

    {:ok, base: base}
  end

  defp bind(dir) do
    mod = Module.concat(__MODULE__, "Bound#{System.unique_integer([:positive])}")

    Code.compile_quoted(
      quote do
        defmodule unquote(mod) do
          use Mjolnir.CallPage.Bound, dir: unquote(dir)
        end
      end
    )

    mod
  end

  defp asset(dir, name), do: Path.join([dir, "assets", Fixture.build(), name])

  test "bytes are bound at compile time: later edits, substitution and symlinks change nothing",
       %{base: base} do
    dir = Path.join(base, "page")
    shell = Fixture.write!(dir)
    mod = bind(dir)
    {:ok, page} = mod.page()
    assert page.shell == shell
    assert {Fixture.boot(), "text/javascript"} == page.assets["boot.js"]

    # Post-package mutation: change an asset AND its manifest entry, then swap the assets parent
    # for a symlink to attacker bytes. The compiled module still serves the original bytes.
    # A CONSISTENT substitution: the asset and its manifest entry both change, so a runtime
    # (re)loader would accept and serve the new bytes.
    evil_js = "export const EVIL = 1;\n"
    File.write!(asset(dir, "boot.js"), evil_js)
    mpath = Path.join(dir, "manifest.json")

    manifest =
      mpath
      |> File.read!()
      |> Jason.decode!()
      |> Map.update!("assets", fn assets ->
        Enum.map(assets, fn
          %{"name" => "boot.js"} = a ->
            %{
              a
              | "sha256" => Base.encode16(:crypto.hash(:sha256, evil_js), case: :lower),
                "size" => byte_size(evil_js)
            }

          a ->
            a
        end)
      end)

    File.write!(mpath, Jason.encode!(manifest))
    assert {:ok, %{assets: %{"boot.js" => {^evil_js, _}}}} = CallPage.load(dir)
    assert {:ok, ^page} = mod.page()
    evil = Path.join(base, "evil")
    File.mkdir_p!(evil)
    File.rename!(Path.join(dir, "assets"), Path.join(base, "moved"))
    File.ln_s!(evil, Path.join(dir, "assets"))
    assert {:ok, ^page} = mod.page()

    # And the directory change is noticed for recompilation.
    assert mod.__mix_recompile__?()
  end

  test "unchanged directory does not ask to recompile", %{base: base} do
    dir = Path.join(base, "page")
    Fixture.write!(dir)
    refute bind(dir).__mix_recompile__?()
  end

  test "an absent directory binds to :not_embedded", %{base: base} do
    assert bind(Path.join(base, "absent")).page() == {:error, :not_embedded}
  end

  test "a present but invalid directory fails the compile", %{base: base} do
    dir = Path.join(base, "page")
    Fixture.write!(dir)
    File.write!(asset(dir, "boot.js"), "tampered")

    assert_raise CompileError, ~r/present but invalid \(asset_not_regular_or_size\)/, fn ->
      bind(dir)
    end

    File.rm!(asset(dir, "boot.js"))
    File.ln_s!(Path.join(base, "elsewhere.js"), asset(dir, "boot.js"))
    assert_raise CompileError, ~r/present but invalid/, fn -> bind(dir) end
  end

  describe "require_page!/0 (startup)" do
    test "off: no call origin and no ingress socket" do
      Application.delete_env(:mjolnir, :call_origin)
      Application.delete_env(:mjolnir, :call_tls_ingress_socket)
      Application.put_env(:mjolnir, :call_page_dir, "/nonexistent-call-page")
      assert CallPage.require_page!() == :ok
    end

    test "enabled with a valid page", %{base: base} do
      dir = Path.join(base, "page")
      Fixture.write!(dir)
      CallPage.forget(dir)
      Application.put_env(:mjolnir, :call_page_dir, dir)
      Application.put_env(:mjolnir, :call_origin, "https://call.example.test")
      assert CallPage.require_page!() == :ok
      CallPage.forget(dir)
    end

    test "enabled (origin or ingress socket) without a page raises an actionable error",
         %{base: base} do
      missing = Path.join(base, "none")
      Application.put_env(:mjolnir, :call_page_dir, missing)

      for {k, v} <- [
            call_origin: "https://call.example.test",
            call_tls_ingress_socket: "/run/x/ingress.sock"
          ] do
        Application.delete_env(:mjolnir, :call_origin)
        Application.delete_env(:mjolnir, :call_tls_ingress_socket)
        Application.put_env(:mjolnir, k, v)
        CallPage.forget(missing)

        err = assert_raise RuntimeError, fn -> CallPage.require_page!() end
        assert err.message =~ "MJOLNIR_CALL_ARTIFACT"
        assert err.message =~ "manifest_missing"
      end
    end
  end

  describe "require_relays!/0 (startup, release-readiness audit G4)" do
    @signals [
      call_origin: "https://call.example.test",
      call_tls_ingress_socket: "/run/x/ingress.sock"
    ]

    setup do
      for k <- [:call_origin, :call_tls_ingress_socket, :call_relays],
          do: Application.delete_env(:mjolnir, k)

      :ok
    end

    test "off: a missing or invalid relay list changes nothing" do
      assert CallPage.require_relays!() == :ok
      Application.put_env(:mjolnir, :call_relays, "nonsense")
      assert CallPage.require_relays!() == :ok
    end

    test "enabled with a valid list" do
      for {k, v} <- @signals,
          relays <- ["https://r.example.test:443", "https://a:1, https://b:2"] do
        Application.put_env(:mjolnir, k, v)
        Application.put_env(:mjolnir, :call_relays, relays)
        assert CallPage.require_relays!() == :ok
        Application.delete_env(:mjolnir, k)
      end
    end

    test "enabled with a missing or invalid list raises and names the variable" do
      five = Enum.map_join(1..5, " ", &"https://r#{&1}.example.test:443")

      bad = [
        {nil, "not set"},
        {"", "not set"},
        {" ,", "invalid"},
        {"https://r.example.test", "invalid"},
        {"http://r.example.test:443", "invalid"},
        {"https://r.example.test:70000", "invalid"},
        {"https://good.example.test:443 bad", "invalid"},
        {five, "invalid"}
      ]

      for {k, v} <- @signals, {relays, state} <- bad do
        Application.put_env(:mjolnir, k, v)
        Application.put_env(:mjolnir, :call_relays, relays)
        err = assert_raise ArgumentError, fn -> CallPage.require_relays!() end
        assert err.message =~ "MJOLNIR_CALL_RELAYS is #{state}", inspect(relays)
        Application.delete_env(:mjolnir, k)
      end
    end

    test "the application refuses to start, before any child", %{base: base} do
      dir = Path.join(base, "page")
      Fixture.write!(dir)
      CallPage.forget(dir)
      Application.put_env(:mjolnir, :call_page_dir, dir)
      Application.put_env(:mjolnir, :call_origin, "https://call.example.test")

      # The supervisor name is already taken here, so a start that gets past the check returns
      # {:error, {:already_started, _}} instead of raising.
      assert_raise ArgumentError, ~r/MJOLNIR_CALL_RELAYS is not set/, fn ->
        Mjolnir.Application.start(:normal, [])
      end

      CallPage.forget(dir)
    end
  end
end
