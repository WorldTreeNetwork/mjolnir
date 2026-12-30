defmodule Mjolnir.Gateway.CertSupervisor do
  @moduledoc """
  The supervisor of `Mjolnir.Gateway.CertRequests`, so that no failure of that
  process stops the controller or keeps it from starting.

  It restarts the process up to three times in five seconds and then gives up.
  The controller does not start it again (`restart: :temporary`), and a start that
  fails is logged and passed over. Without the process nothing is requested or
  withdrawn, calls to it say so, and what it published last stays in force: the
  one-shot issue goes on as that value says. Each start of the process publishes
  one before the process exists: with an empty allow-list and no requests file it
  permits every name, and otherwise none. Where this supervisor fails before that,
  `start_link/1` sees to that first value itself. A restart of the controller brings the
  process back, and so does, on the node,

      Supervisor.start_child(Mjolnir.Supervisor, Mjolnir.Gateway.CertSupervisor)
  """

  use Supervisor, restart: :temporary

  require Logger

  alias Mjolnir.Gateway.CertRequests

  @doc "Options are those of the process, and `:name`."
  def start_link(opts) do
    {name, opts} = Keyword.pop(opts, :name, __MODULE__)

    with {:error, reason} <- Supervisor.start_link(__MODULE__, opts, name: name) do
      Logger.error("Gateway.CertSupervisor: the certificate requests did not start")
      Logger.debug("Gateway.CertSupervisor: #{inspect(reason)}")
      look_first(opts)
      :ignore
    end
  end

  # The start can fail before that of the process, and then there is no value.
  # Whatever this raises would end the start of the controller.
  defp look_first(opts) do
    CertRequests.look_first(opts)
  catch
    kind, _ -> Logger.error("Gateway.CertSupervisor: the first look failed: #{kind}")
  end

  @impl true
  def init(opts) do
    Supervisor.init([{CertRequests, opts}],
      strategy: :one_for_one,
      max_restarts: 3,
      max_seconds: 5
    )
  end
end
