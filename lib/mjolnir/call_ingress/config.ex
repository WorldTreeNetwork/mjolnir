defmodule Mjolnir.CallIngress.Config do
  @moduledoc """
  Configuration of the TLS-only call ingress listener (add-call-e2ee C3 P1, advise d29b586e §1).

  `MJOLNIR_CALL_TLS_INGRESS_SOCKET` unset (or empty): `:disabled`, no listener and no route
  change. Set: every field below must be valid, or `{:error, reason}` and startup fails. There is
  no partial or TCP fallback.

    * `call_origin` — a canonical `https://` origin (`Mjolnir.CallPage.parse_origin/1`). Its host
      and resolved port (default 443) are the external authority every request must carry. A
      local `http://` testing origin is refused here: this listener asserts external HTTPS.
    * `call_tls_ingress_socket` — an absolute, normalized path (no `.`, `..`, `//` or trailing
      `/`) inside a dedicated directory below `/`, short enough for `sun_path`.
    * `call_tls_ingress_owner`, `call_tls_ingress_group` — explicit numeric uid and gid. The
      directory and socket are owned by `owner`; `group` (the gateway's) gets traversal of the
      directory and connect on the socket, never directory write.
  """

  @enforce_keys [:path, :dir, :owner, :group, :host, :port]
  defstruct @enforce_keys

  @type t :: %__MODULE__{
          path: String.t(),
          dir: String.t(),
          owner: non_neg_integer(),
          group: non_neg_integer(),
          host: String.t(),
          port: 1..65_535
        }

  # sun_path is 104 bytes on macOS and 108 on Linux, including the terminating NUL.
  @max_path 100
  @id ~r/\A(0|[1-9][0-9]{0,9})\z/
  @component ~r/\A[A-Za-z0-9_][A-Za-z0-9._-]*\z/

  @spec load(keyword()) :: :disabled | {:ok, t()} | {:error, atom()}
  def load(env \\ Application.get_all_env(:mjolnir)) do
    case Keyword.get(env, :call_tls_ingress_socket) do
      p when p in [nil, ""] -> :disabled
      path -> validate(path, env)
    end
  end

  defp validate(path, env) do
    with {:ok, host, port} <- origin(Keyword.get(env, :call_origin)),
         {:ok, dir} <- socket_path(path),
         {:ok, owner} <- id(Keyword.get(env, :call_tls_ingress_owner), :owner_invalid),
         {:ok, group} <- id(Keyword.get(env, :call_tls_ingress_group), :group_invalid) do
      {:ok, %__MODULE__{path: path, dir: dir, owner: owner, group: group, host: host, port: port}}
    end
  end

  defp origin(text) do
    case Mjolnir.CallPage.parse_origin(text) do
      {"https", host, port} -> {:ok, host, port}
      _ -> {:error, :origin_invalid}
    end
  end

  defp socket_path(path) when is_binary(path) do
    parts = String.split(path, "/")

    ok =
      byte_size(path) <= @max_path and String.starts_with?(path, "/") and length(parts) >= 3 and
        Enum.all?(tl(parts), &(Regex.match?(@component, &1) and &1 not in [".", ".."]))

    if ok, do: {:ok, Path.dirname(path)}, else: {:error, :socket_path_invalid}
  end

  defp socket_path(_), do: {:error, :socket_path_invalid}

  defp id(n, _) when is_integer(n) and n >= 0, do: {:ok, n}

  defp id(s, err) when is_binary(s) do
    if Regex.match?(@id, s), do: {:ok, String.to_integer(s)}, else: {:error, err}
  end

  defp id(_, err), do: {:error, err}
end
