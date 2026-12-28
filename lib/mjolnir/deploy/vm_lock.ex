defmodule Mjolnir.Deploy.VmLock do
  @moduledoc """
  Node-local exclusion for one canonical VM id.

  The second element of a `:global` lock id is the requester. Each process
  supplies itself, so two processes exclude each other and one process may
  re-enter. Builds and publications stay outside this lock.
  """

  @spec transact(String.t(), (-> term())) :: term()
  def transact(vm_id, fun) when is_binary(vm_id) and is_function(fun, 0) do
    :global.trans({Mjolnir.VmId.storage_id(vm_id), self()}, fun, [node()])
  end
end
