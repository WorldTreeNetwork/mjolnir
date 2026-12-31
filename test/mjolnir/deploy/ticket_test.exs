defmodule Mjolnir.Deploy.TicketTest do
  # mjolnir-z1ig: a guest whose Iroh is ready after the boot's own wait.
  use ExUnit.Case, async: true

  alias Mjolnir.Deploy.Runtime
  alias Mjolnir.Deploy.Ticket

  # The VM process as `Mjolnir.VM.get_ticket/1` and `await_pty/2` ask it. `probes`
  # is what each live question finds; the last one repeats.
  defmodule StandIn do
    use GenServer, restart: :temporary

    def start_link({id, state, probes, test}) do
      name = {:via, Registry, {Mjolnir.VMRegistry, id}}
      GenServer.start_link(__MODULE__, {state, probes, test}, name: name)
    end

    @impl true
    def init(state), do: {:ok, state}

    @impl true
    def handle_call(:guest_kind, _from, s), do: {:reply, :linux, s}
    def handle_call(:get_state, _from, {vm, _, _} = s), do: {:reply, vm, s}

    def handle_call({:await_pty, timeout}, _from, {vm, [probe | rest], test}) do
      send(test, {:probed, timeout})
      rest = if rest == [], do: [probe], else: rest

      case probe do
        :ready -> {:reply, {:ok, "zlate"}, {%{vm | ticket: "zlate"}, rest, test}}
        :no_iroh -> {:reply, {:ok, vm.id}, {vm, rest, test}}
        :late -> {:reply, {:error, :timeout}, {vm, rest, test}}
        :dies -> {:stop, :shutdown, {vm, rest, test}}
      end
    end
  end

  defp vm(probes, ticket \\ nil) do
    id = Mjolnir.VmId.generate()
    state = %Mjolnir.VM{id: id, state: :running, ticket: ticket}
    start_supervised!({StandIn, {id, state, probes, self()}})
    id
  end

  test "a recorded ticket is returned without a question to the guest" do
    assert Ticket.get(vm([:dies], "zboot")) == {:ok, "zboot"}
    refute_received {:probed, _}
  end

  test "a guest that is ready later is asked, and its ticket is recorded" do
    id = vm([:late, :ready])

    assert Ticket.get(id) == {:error, :not_ready}
    assert Ticket.get(id) == {:ok, "zlate"}
    assert Mjolnir.VM.get_ticket(id) == {:ok, "zlate"}
    assert_received {:probed, timeout}
    assert timeout in 1_000..2_000
  end

  test "a guest that is never ready stays not ready" do
    id = vm([:late])
    for _ <- 1..3, do: assert(Ticket.get(id) == {:error, :not_ready})
  end

  test "the VM id that a VM without Iroh answers is not taken for a ticket" do
    assert Ticket.get(vm([:no_iroh])) == {:error, :not_ready}
  end

  test "a VM that ends during the question does not take the caller with it" do
    id = vm([:dies])
    assert Ticket.get(id) == {:error, :not_ready}
    assert_received {:probed, _}
  end

  test "a VM that is not there is not found" do
    assert Ticket.get(Mjolnir.VmId.generate()) == {:error, :not_found}
  end

  # The default op, through the wait of a deploy.
  describe "Runtime.start/4" do
    test "gets the ticket of a guest that is ready later" do
      assert {:ok, %{ticket: "zlate"}} = deploy(vm([:late, :ready]), 5_000)
    end

    test "ends with :ticket_timeout when the guest is never ready" do
      assert {:error, reason} = deploy(vm([:late]), 600)
      assert inspect(reason) =~ "ticket_timeout"
    end

    test "ends with a ticket error when the VM is gone" do
      assert {:error, reason} = deploy(vm([:dies]), 5_000)
      assert inspect(reason) =~ "{:ticket_error, :not_found}"
    end
  end

  defp deploy(id, ticket_timeout) do
    ops = %{
      spawn: fn _ -> {:ok, %{id: id}} end,
      exec: fn _, _, _ -> {:ok, ""} end,
      registry_get: fn _ -> {:error, :not_found} end,
      registry_put: fn _, attrs -> {:ok, attrs} end,
      stop: fn _ -> :ok end
    }

    plan = %{start_command: "node index.js", port: 3000}

    Runtime.start("app", "deploy-z1ig", plan,
      ops: ops,
      gateway_domain: "vm.example.test",
      ticket_timeout: ticket_timeout
    )
  end
end
