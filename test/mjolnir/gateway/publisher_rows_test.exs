defmodule Mjolnir.Gateway.PublisherRowsTest do
  @moduledoc """
  What the publisher makes of the declarations in a check, with the endpoints of
  this gateway (typed) and with the check of an earlier binary (untyped): D4, D5.
  """

  use ExUnit.Case, async: false

  import ExUnit.CaptureLog

  alias Mjolnir.Gateway.Publisher
  alias Mjolnir.Gateway.RouteReconciler
  alias Mjolnir.Test.GatewayCutover, as: Cutover
  alias Mjolnir.Test.GatewaySim, as: Sim

  @domain "app.example.com"
  @hand "gateway.d/hand.toml"

  setup do
    ctx = Cutover.start!()
    Cutover.seed!(ctx, "app", ctx.b, @domain)
    %{ctx: ctx}
  end

  defp publish(ctx, more \\ []) do
    Publisher.render(
      Keyword.merge(
        Sim.opts(ctx.sim) ++
          [
            registry: ctx.registry,
            running_vm_ids: [ctx.a, ctx.b],
            extra_domains: [],
            ip_resolver: &if(&1 == ctx.b, do: "10.0.0.2", else: "10.0.0.1"),
            bin: "/opt/gw/mjolnir-gateway"
          ],
        more
      )
    )
  end

  # The names left out of a confirmed publication, and how many routes it has.
  defp outcome({:ok, routes, {:confirmed, _, {_, _, _, _}}}), do: {length(routes), []}

  defp outcome({:ok, routes, {:confirmed, _, names, {_, _, _, _}}}),
    do: {length(routes), names}

  defp outcome(other), do: other

  # A second declaration, saved after the publication's first check.
  defp second_declaration(ctx, backend) do
    Sim.hook(ctx.sim, :check, fn {_, n, result} ->
      if n == 1, do: Sim.save!(ctx.sim, @hand, Sim.route(@domain, backend))
      result
    end)
  end

  test "our route is recognised in both, and one line says that the check was untyped", %{
    ctx: ctx
  } do
    typed = capture_log(fn -> assert outcome(publish(ctx)) == {1, []} end)
    refute typed =~ "untyped"

    Sim.set(ctx.sim, untyped: true)
    Sim.remove!(ctx.sim, "gateway.d/apps.toml")
    before = Sim.count(ctx.sim, :check)
    log = capture_log(fn -> assert outcome(publish(ctx)) == {1, []} end)
    assert Sim.count(ctx.sim, :check) - before == 3
    assert [_, _] = String.split(log, "untyped")
    assert log =~ "/opt/gw/mjolnir-gateway"
  end

  for {backend, typed, untyped} <- [
        {"[::ffff:10.0.0.2]:3000", :kept, :rival},
        {"[::ffff:10.0.0.2%0]:3000", :kept, :rival},
        {"[::ffff:10.0.0.2%3]:3000", :rival, :rival},
        {"10.0.0.2:0", :rival, :rival},
        {"10.0.0.2:3000", :kept, :kept}
      ],
      {mode, expected} <- [typed: typed, untyped: untyped] do
    test "a second declaration at #{backend}, #{mode}: #{expected}", %{ctx: ctx} do
      Sim.set(ctx.sim, untyped: unquote(mode == :untyped))
      second_declaration(ctx, unquote(backend))

      log =
        capture_log(fn ->
          expected = if unquote(expected) == :rival, do: {0, [@domain]}, else: {1, []}
          assert outcome(publish(ctx)) == expected
        end)

      assert log =~ "another declaration in #{@hand}" == (unquote(expected) == :rival)
    end
  end

  for mode <- [:typed, :untyped] do
    test "another file's copy does not stand in for our declaration, #{mode}", %{ctx: ctx} do
      Sim.set(ctx.sim, untyped: unquote(mode == :untyped))
      Sim.save!(ctx.sim, "gateway.d/apps.toml", "# before\n")

      Sim.hook(ctx.sim, :check, fn {call, _, {:ok, body} = result} ->
        if call[:replace] do
          copies = for host <- body["hosts"], do: Map.put(host, "source", @hand)
          assert copies != []
          {:ok, %{body | "hosts" => copies}}
        else
          result
        end
      end)

      assert publish(ctx) == {:error, :route_not_in_check}
      assert File.read!(ctx.sim.path) == "# before\n"
      assert Sim.count(ctx.sim, :reload) == 0
    end

    # The source alone is ours. Whatever is checked after it sees the candidate as
    # it then is, so a route that was left out for this row would go live missing.
    test "our declaration at another endpoint refuses the publication, #{mode}", %{ctx: ctx} do
      Sim.set(ctx.sim, untyped: unquote(mode == :untyped))
      Sim.save!(ctx.sim, "gateway.d/apps.toml", "# before\n")

      Sim.hook(ctx.sim, :check, fn {call, n, {:ok, body} = result} ->
        if n == 2 do
          assert call[:replace]
          assert [%{"fqdn" => @domain, "source" => "gateway.d/apps.toml"} = host] = body["hosts"]
          assert host["backend"] == "10.0.0.2:3000"
          assert is_map_key(host, "tcp") == unquote(mode == :typed)
          {:ok, %{body | "hosts" => [elsewhere(host)]}}
        else
          result
        end
      end)

      assert publish(ctx) == {:error, :route_not_in_check}
      assert File.read!(ctx.sim.path) == "# before\n"
      assert File.ls!(Path.dirname(ctx.sim.path)) == ["apps.toml"]
      assert Sim.count(ctx.sim, :reload) == 0
    end

    # The registry has no row for the name, so only the rival check can say it.
    test "a wanted port 0 is left out and retried, #{mode}", %{ctx: ctx} do
      Sim.set(ctx.sim, untyped: unquote(mode == :untyped))
      Sim.save!(ctx.sim, @hand, Sim.route("x.example.com", "10.0.0.1:0"))
      left_out_and_retried(ctx, %{fqdn: "x.example.com", vm_id: ctx.a, port: 0})
    end

    test "a wanted name that a unix route holds is left out and retried, #{mode}", %{ctx: ctx} do
      Sim.set(ctx.sim, untyped: unquote(mode == :untyped))
      Sim.save!(ctx.sim, @hand, Sim.route("x.example.com", "unix:/run/x.sock"))
      left_out_and_retried(ctx, %{fqdn: "x.example.com", vm_id: ctx.a, port: 3000})
    end
  end

  defp elsewhere(%{"tcp" => tcp} = host),
    do: %{host | "backend" => "10.0.0.9:3000", "tcp" => %{tcp | "ip" => "10.0.0.9"}}

  defp elsewhere(host), do: %{host | "backend" => "10.0.0.9:3000"}

  # Which check it is: the one before the build, or that of the candidate.
  for {check, nth} <- [first: 1, candidate: 2], body <- [[], [apexes: []], "body", 7, nil] do
    test "a #{check} check of the seam that is #{inspect(body)} is no check", %{ctx: ctx} do
      Sim.save!(ctx.sim, "gateway.d/apps.toml", "# before\n")

      Sim.hook(ctx.sim, :check, fn {_, n, result} ->
        if n == unquote(nth), do: {:ok, unquote(body)}, else: result
      end)

      assert publish(ctx) == {:error, :gateway_config_unreadable}
      assert File.read!(ctx.sim.path) == "# before\n"
      assert File.ls!(Path.dirname(ctx.sim.path)) == ["apps.toml"]
      assert Sim.count(ctx.sim, :check) == unquote(nth)
      assert Sim.count(ctx.sim, :reload) == 0
    end
  end

  defp left_out_and_retried(ctx, extra) do
    capture_log(fn ->
      name = Cutover.reconciler!(ctx, retry_ms: 20, render: [extra_domains: [extra]])
      assert {:ok, :confirmed, _, ["x.example.com"], _} = RouteReconciler.publish(name)
      checks = Sim.count(ctx.sim, :check)

      assert Enum.any?(1..100, fn _ ->
               Process.sleep(20) && Sim.count(ctx.sim, :check) > checks
             end)

      stop_supervised!(name)
    end)
  end
end
