defmodule Mjolnir.CallIngress do
  @moduledoc """
  The TLS-only call ingress listener (add-call-e2ee C3 P1, advise d29b586e).

  A Bandit HTTP/1.1 listener on a Unix socket that only the gateway's TLS side dials
  (`openspec/changes/add-call-e2ee/spikes/c3-ingress/GATEWAY-UNIX.md`). Its only plug is
  `Mjolnir.CallIngress.Plug`. Opt-in: `child_specs/0` is `[]` unless
  `MJOLNIR_CALL_TLS_INGRESS_SOCKET` is set, and raises (failing startup) when it is set with
  invalid configuration (`Mjolnir.CallIngress.Config`).

  Supervision (`:one_for_all`, independent child of the controller):

      Prepare  — custody before bind (directory locked 0700, stale own socket reclaimed)
      Bandit   — binds inside the locked directory; HTTP/2 and WebSocket off; bounded reads
      Seal     — socket 0660, then directory 0750; on shutdown removes only its own inode

  Any crash restarts all three in order, so a restarted listener is sealed again from a locked
  directory. The main controller's routing, including its fail-closed forwarded-peer mode, is
  unchanged.
  """

  use Supervisor
  alias Mjolnir.CallIngress.{Config, Custody}

  @read_timeout 15_000
  @shutdown_timeout 5_000

  @doc "Children for the controller supervisor: `[]` when disabled; raises when invalid."
  def child_specs do
    case Config.load() do
      :disabled -> []
      {:ok, cfg} -> [{__MODULE__, cfg}]
      {:error, reason} -> raise ArgumentError, "call ingress: invalid configuration (#{reason})"
    end
  end

  def child_spec(%Config{} = cfg) do
    %{id: __MODULE__, start: {__MODULE__, :start_link, [cfg]}, type: :supervisor}
  end

  def start_link(%Config{} = cfg), do: Supervisor.start_link(__MODULE__, cfg)

  @impl true
  def init(cfg) do
    bandit =
      {Bandit,
       plug: {Mjolnir.CallIngress.Plug, %{host: cfg.host, port: cfg.port}},
       scheme: :http,
       port: 0,
       ip: {:local, cfg.path},
       startup_log: false,
       http_2_options: [enabled: false],
       websocket_options: [enabled: false],
       thousand_island_options: [
         read_timeout: @read_timeout,
         shutdown_timeout: @shutdown_timeout,
         num_acceptors: 4,
         num_connections: 1024
       ]}

    Supervisor.init(
      [
        Supervisor.child_spec({__MODULE__.Prepare, cfg}, id: :prepare),
        Supervisor.child_spec(bandit, id: :bandit),
        Supervisor.child_spec({__MODULE__.Seal, cfg}, id: :seal)
      ],
      strategy: :one_for_all,
      max_restarts: 3,
      max_seconds: 10
    )
  end

  defmodule Prepare do
    @moduledoc false
    use GenServer, restart: :permanent

    def start_link(cfg), do: GenServer.start_link(__MODULE__, cfg)

    @impl true
    def init(cfg) do
      case Custody.prepare(cfg) do
        :ok -> {:ok, cfg}
        {:error, reason} -> {:stop, {:call_ingress_custody, reason}}
      end
    end
  end

  defmodule Seal do
    @moduledoc false
    use GenServer, restart: :permanent

    def start_link(cfg), do: GenServer.start_link(__MODULE__, cfg)

    @impl true
    def init(cfg) do
      Process.flag(:trap_exit, true)

      case Custody.seal(cfg) do
        {:ok, inode} -> {:ok, {cfg, inode}}
        {:error, reason} -> {:stop, {:call_ingress_custody, reason}}
      end
    end

    @impl true
    def terminate(_reason, {cfg, inode}), do: Custody.release(cfg, inode)
  end
end
