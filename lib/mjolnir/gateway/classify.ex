defmodule Mjolnir.Gateway.Classify do
  @moduledoc """
  The class of a host, as the gateway binary gives it.

  The issuer asks this before HTTP-01 on a site alias: `:local` and `:iroh`
  never reach the sites resolver, `:parked` and `:reject` do. The answer is that
  of `mjolnir-gateway config classify`; nothing here reads the gateway's
  configuration.

  A controller without a gateway (`:gateway_routes_enabled` false) has nobody to
  ask. It starts no process and answers `{:error, :gateway_config_unreadable}`,
  as when the binary gives no answer.

  A test gives a class with `Process.put(:mjolnir_gateway_classify, fun)`.
  """

  alias Mjolnir.Gateway.Config

  @type kind :: :local | :iroh | :parked | :reject

  @doc "Classify `host` using the gateway config on disk."
  @spec for_host(String.t()) :: {:ok, kind()} | {:error, :gateway_config_unreadable}
  def for_host(host) when is_binary(host) do
    case Process.get(:mjolnir_gateway_classify) do
      nil -> Config.classify_host(host)
      fun -> fun.(host)
    end
  end
end
