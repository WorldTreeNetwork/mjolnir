defmodule Mjolnir.Forge.Transport.SSH do
  @moduledoc """
  Observe a remote host through one OpenSSH ControlMaster.

  `ssh(1)` is invoked with `ControlMaster=auto` and a per-host `ControlPath`,
  so later reads reuse the multiplexed connection. There is no shell: the
  host and the remote command are separate argv. Apply is not this module.

  Tests replace the runner with `:forge_ssh_runner`, a fun of arity 1 that
  receives the argv and returns `{output, exit_code}`.
  """

  @spec read_file(String.t(), String.t()) :: {:ok, binary()} | :missing | {:error, term()}
  def read_file(host, path) when is_binary(host) and is_binary(path) do
    argv = [
      "-o",
      "BatchMode=yes",
      "-o",
      "ControlMaster=auto",
      "-o",
      "ControlPersist=60",
      "-o",
      "ControlPath=" <> control_path(host),
      host,
      "cat",
      "--",
      path
    ]

    case run(argv) do
      {out, 0} ->
        {:ok, out}

      {out, 255} ->
        _ = out
        {:error, :ssh_disconnected}

      {out, code} ->
        if missing?(out), do: :missing, else: {:error, {:ssh_refused, code}}
    end
  end

  defp missing?(out) do
    text = to_string(out)
    String.contains?(text, "No such file") or String.contains?(text, "not found")
  end

  defp run(argv) do
    case Application.get_env(:mjolnir, :forge_ssh_runner) do
      fun when is_function(fun, 1) -> fun.(argv)
      _ -> System.cmd(System.find_executable("ssh") || "ssh", argv, stderr_to_stdout: true)
    end
  end

  # ControlPath has a small length limit. Hash the host into the socket name.
  defp control_path(host) do
    digest = :crypto.hash(:sha256, host) |> Base.encode16(case: :lower) |> binary_part(0, 16)
    Path.join(System.tmp_dir!(), "mjolnir-forge-" <> digest)
  end
end
