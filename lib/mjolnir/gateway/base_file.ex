defmodule Mjolnir.Gateway.BaseFile do
  @moduledoc false

  @doc "One node-wide lock around a read-modify-write of the base gateway.toml."
  @spec transact((-> result)) :: result when result: term()
  def transact(fun) when is_function(fun, 0) do
    :global.trans({__MODULE__, :gateway_toml}, fun, [node()])
  end
end
