defmodule Mjolnir.Gateway.CertSupervisor do
  @moduledoc """
  The supervisor of `Mjolnir.Gateway.CertRequests`, so that no failure of that
  process stops the controller or keeps it from starting.

  It restarts the process up to three times in five seconds and then gives up.
  The controller does not start it again (`restart: :temporary`), and a start that
  fails is logged and passed over. Without the process nothing is requested or
  withdrawn, calls to it say so, and what it published last stays in force: the
  one-shot issue goes on as that value says. Each start of the process publishes
  one before the process exists: with an empty allow-list, no requests file and no
  request known from before it permits every name, and otherwise none. It keeps the
  reasons `:unreadable` and `:lost`, which only a new start of the controller ends. A
  restart of the controller brings the process back, and so does, on the node,

      Supervisor.start_child(Mjolnir.Supervisor, Mjolnir.Gateway.CertSupervisor)

  ## The start

  The controller waits for none of this. `start_link/1` starts a process for the
  first look and this supervisor with one task under it, and returns. It takes no
  lock, reads no file, logs nothing and asks no other process. The look can last
  seconds. When it is over, the task starts the requests process. The look is linked
  to nothing and ends by itself at its bound. So it publishes also when this
  supervisor does not start or is lost, and nobody has to look twice.

  When the requests process does not start, this supervisor ends. The task then
  stays, idle, so that however it is lost it is started again and finds what is to
  be done. If that happens too often the supervisor ends too, and the start by hand
  works.

  A restart of the process, by this supervisor, looks in this supervisor.
  """

  use Supervisor, restart: :temporary

  require Logger

  alias Mjolnir.Gateway.CertRequests

  @doc "Options are those of the process, and `:name`."
  def start_link(opts) do
    {name, opts} = Keyword.pop(opts, :name, __MODULE__)
    first = CertRequests.look_first(opts)

    with {:error, reason} <- Supervisor.start_link(__MODULE__, first, name: name) do
      # A log can wait for its handler.
      spawn(fn -> not_started(reason) end)
      :ignore
    end
  end

  @impl true
  def init({look, opts}) do
    own = self()

    starter = {Task, fn -> start_requests(own, look, opts) end}

    Supervisor.init([Supervisor.child_spec(starter, restart: :permanent)],
      strategy: :one_for_one,
      max_restarts: 3,
      max_seconds: 5
    )
  end

  defp start_requests(own, look, opts) do
    ref = Process.monitor(look)
    receive do: ({:DOWN, ^ref, _, _, _} -> :ok)

    # The one before this task can have been lost with its work done.
    with {:error, reason} <- Supervisor.start_child(own, {CertRequests, opts}),
         false <- List.keymember?(Supervisor.which_children(own), CertRequests, 0) do
      not_started(reason)
      # It would stand in the way of the next start by hand.
      Supervisor.stop(own, :shutdown)
    end

    Process.sleep(:infinity)
  end

  defp not_started(reason) do
    Logger.error("Gateway.CertSupervisor: the certificate requests did not start")
    Logger.debug("Gateway.CertSupervisor: #{inspect(reason)}")
  end
end
