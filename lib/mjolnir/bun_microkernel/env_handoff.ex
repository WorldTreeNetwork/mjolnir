defmodule Mjolnir.BunMicrokernel.EnvHandoff do
  @moduledoc """
  The host side of the one-shot environment handoff, per boot.

  Elixir has no pidfd, so the work is done by `priv/bun_env_handoff.py`,
  opened as a port owned by the booting VM process. Its argv carries only
  paths, unit names and a relative deadline. The encoded frame goes to its
  stdin as one packet and is never written to a file, argv or log. The
  helper reports status words only.

  `arm/1` returns once the helper has pinned the Cloud Hypervisor API peer
  and bound the listener; vm.boot comes after that. `await/2` waits for the
  delivery. `cancel/1` closes the port: the helper sees EOF on stdin,
  unlinks the listener and exits without sending. If the owning process
  dies, the port closes the same way.
  """

  require Logger

  defstruct [:port, :pid, :listen_path, :deadline_mono, rejected: 0]

  @type t :: %__MODULE__{}

  @doc """
  Options: `:api_socket`, `:listen_path`, `:frame`, `:scope` (unit name),
  `:slice`, `:deadline_mono` (absolute, `System.monotonic_time(:millisecond)`),
  optional `:vmm_exe` (default the configured cloud-hypervisor binary) and
  `:python` / `:script` for tests.
  """
  @spec arm(keyword()) :: {:ok, t()} | {:error, term()}
  def arm(opts) do
    frame = Keyword.fetch!(opts, :frame)
    deadline = Keyword.fetch!(opts, :deadline_mono)
    remaining = deadline - now()

    with {:ok, python} <- python(opts),
         {:ok, exe} <- vmm_exe(opts),
         true <- remaining > 0 || {:error, {:env_handoff, :timeout}} do
      args = [
        "-I",
        Keyword.get(opts, :script, script()),
        Keyword.fetch!(opts, :api_socket),
        Keyword.fetch!(opts, :listen_path),
        exe,
        Keyword.fetch!(opts, :slice),
        Keyword.fetch!(opts, :scope),
        Integer.to_string(remaining)
      ]

      port =
        Port.open({:spawn_executable, python}, [
          :binary,
          :exit_status,
          :use_stdio,
          {:packet, 4},
          args: args
        ])

      true = Port.command(port, frame)

      handle = %__MODULE__{
        port: port,
        listen_path: Keyword.fetch!(opts, :listen_path),
        deadline_mono: deadline
      }

      case receive_status(handle) do
        {:armed, pid, handle} ->
          {:ok, %{handle | pid: pid}}

        {:error, reason, _handle} ->
          close(port)
          {:error, {:env_handoff, reason}}
      end
    end
  end

  @doc "Wait for delivery. `:ok` only when the helper reports `delivered`."
  @spec await(t()) :: :ok | {:error, term()}
  def await(%__MODULE__{} = handle) do
    case receive_status(handle) do
      {:delivered, handle} ->
        drain_exit(handle.port)

        if handle.rejected > 0,
          do: Logger.warning("env handoff refused #{handle.rejected} foreign connection(s)")

        :ok

      {:error, reason, _handle} ->
        close(handle.port)
        {:error, {:env_handoff, reason}}

      {:armed, _pid, handle} ->
        close(handle.port)
        {:error, {:env_handoff, :protocol}}
    end
  end

  @doc "Discard a pending delivery. Idempotent."
  @spec cancel(t() | nil) :: :ok
  def cancel(%__MODULE__{port: port}), do: close(port)
  def cancel(_), do: :ok

  # The helper's own deadline is the same instant; allow it a moment to
  # report before giving up on it.
  defp receive_status(%__MODULE__{port: port} = handle) do
    wait = max(handle.deadline_mono - now(), 0) + 2_000

    receive do
      {^port, {:data, "armed " <> pid}} ->
        {:armed, String.to_integer(pid), handle}

      {^port, {:data, "delivered"}} ->
        {:delivered, handle}

      {^port, {:data, "rejected_peer " <> _}} ->
        receive_status(%{handle | rejected: handle.rejected + 1})

      {^port, {:data, "error " <> code}} ->
        {:error, code_atom(code), handle}

      {^port, {:data, _other}} ->
        {:error, :protocol, handle}

      {^port, {:exit_status, _}} ->
        {:error, :helper_exited, handle}
    after
      wait -> {:error, :timeout, handle}
    end
  end

  @codes ~w(timeout cancelled vmm_exit vmm_gone vmm_uid_mismatch vmm_exe_mismatch
            vmm_cgroup_unknown vmm_scope_mismatch vmm_identity_changed
            api_socket_unavailable listen_dir_not_private bad_frame write_failed)

  defp code_atom(code) when code in @codes, do: String.to_atom(code)
  defp code_atom("internal_" <> _), do: :helper_internal
  defp code_atom(_), do: :protocol

  defp drain_exit(port) do
    receive do
      {^port, {:exit_status, _}} -> :ok
    after
      1_000 -> close(port)
    end
  end

  defp close(port) when is_port(port) do
    try do
      Port.close(port)
    rescue
      ArgumentError -> :ok
    end

    flush(port)
  end

  defp close(_), do: :ok

  # Drop anything it had already sent.
  defp flush(port) do
    receive do
      {^port, _} -> flush(port)
    after
      0 -> :ok
    end
  end

  defp now, do: System.monotonic_time(:millisecond)

  def script, do: Path.join(:code.priv_dir(:mjolnir), "bun_env_handoff.py")

  defp python(opts) do
    bin = Keyword.get(opts, :python) || Application.get_env(:mjolnir, :python3_bin, "python3")

    case System.find_executable(bin) do
      nil -> {:error, {:env_handoff, :python_missing}}
      path -> {:ok, path}
    end
  end

  defp vmm_exe(opts) do
    bin =
      Keyword.get(opts, :vmm_exe) ||
        Application.get_env(:mjolnir, :cloud_hypervisor_bin, "cloud-hypervisor")

    case System.find_executable(bin) do
      nil -> {:error, {:env_handoff, :vmm_exe_missing}}
      path -> {:ok, path}
    end
  end
end
