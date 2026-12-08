defmodule Mjolnir.BunMicrokernel.EnvFrame do
  @moduledoc """
  Environment frame v1 for the bun-microkernel guest (spec
  `bun-microkernel-guest`, "Environment frame v1").

      "MJE1" | u32 body_len | body
      body = u16 count | count × (u16 key_len | u32 value_len | key | value)

  Network byte order. `body_len` counts the u16 count, so it is 2..65536.
  Keys match `[A-Za-z_][A-Za-z0-9_]*`, are 1..128 bytes and distinct, and
  are none of the reserved names. Values are UTF-8 without NUL; empty
  values, newlines and `=` are kept as they are. At most 128 pairs.

  The guest applies the same rules before it execs Bun. The host checks
  them first so that a map the guest would refuse fails the boot before a
  process starts, and the error names the key, never the value.
  """

  @magic "MJE1"
  @max_body 65_536
  @max_pairs 128
  @max_key 128
  @reserved ~w(BUN_APP PATH LD_PRELOAD LD_LIBRARY_PATH LD_AUDIT MJ_ENV)
  @key_re ~r/\A[A-Za-z_][A-Za-z0-9_]*\z/

  @type env :: %{optional(String.t()) => String.t()}

  def reserved_keys, do: @reserved
  def max_pairs, do: @max_pairs
  def max_body, do: @max_body

  @doc """
  Check a map against the frame rules. Errors name a key, never a value:
  `{:too_many_pairs, n}`, `{:invalid_key, key}`, `{:reserved_key, key}`,
  `{:invalid_value, key}`, `{:body_too_large, bytes}`, `:not_a_map`.
  """
  @spec validate(term()) :: :ok | {:error, term()}
  def validate(env) when is_map(env) do
    cond do
      map_size(env) > @max_pairs ->
        {:error, {:too_many_pairs, map_size(env)}}

      true ->
        with :ok <- validate_pairs(env) do
          size = body_size(env)
          if size > @max_body, do: {:error, {:body_too_large, size}}, else: :ok
        end
    end
  end

  def validate(_), do: {:error, :not_a_map}

  defp validate_pairs(env) do
    Enum.reduce_while(Enum.sort(env), :ok, fn {k, v}, :ok ->
      case validate_pair(k, v) do
        :ok -> {:cont, :ok}
        error -> {:halt, error}
      end
    end)
  end

  defp validate_pair(k, v) do
    cond do
      not is_binary(k) -> {:error, {:invalid_key, inspect_key(k)}}
      byte_size(k) < 1 or byte_size(k) > @max_key -> {:error, {:invalid_key, k}}
      not Regex.match?(@key_re, k) -> {:error, {:invalid_key, k}}
      k in @reserved -> {:error, {:reserved_key, k}}
      not is_binary(v) -> {:error, {:invalid_value, k}}
      not String.valid?(v) -> {:error, {:invalid_value, k}}
      String.contains?(v, <<0>>) -> {:error, {:invalid_value, k}}
      true -> :ok
    end
  end

  # A non-string key is never echoed in full.
  defp inspect_key(k) when is_atom(k), do: Atom.to_string(k)
  defp inspect_key(_), do: "<non-string>"

  defp body_size(env) do
    Enum.reduce(env, 2, fn {k, v}, acc -> acc + 6 + byte_size(k) + byte_size(v) end)
  end

  @doc "Encode a validated map. Pairs are sorted by key so a map has one frame."
  @spec encode(env()) :: {:ok, binary()} | {:error, term()}
  def encode(env) do
    with :ok <- validate(env) do
      pairs =
        env
        |> Enum.sort()
        |> Enum.map(fn {k, v} ->
          [<<byte_size(k)::16, byte_size(v)::32>>, k, v]
        end)

      body = IO.iodata_to_binary([<<map_size(env)::16>> | pairs])
      {:ok, @magic <> <<byte_size(body)::32>> <> body}
    end
  end

  @doc """
  Decode one complete frame with the guest's rules: short or trailing data,
  bad lengths, duplicate keys and invalid pairs are all refused. Used by
  tests to check that `encode/1` round-trips.
  """
  @spec decode(binary()) :: {:ok, env()} | {:error, term()}
  def decode(<<@magic, len::32, rest::binary>>) when len >= 2 and len <= @max_body do
    if byte_size(rest) != len do
      {:error, :length_mismatch}
    else
      <<count::16, pairs::binary>> = rest

      if count > @max_pairs do
        {:error, {:too_many_pairs, count}}
      else
        decode_pairs(pairs, count, %{})
      end
    end
  end

  def decode(_), do: {:error, :bad_header}

  defp decode_pairs(<<>>, 0, acc), do: {:ok, acc}
  defp decode_pairs(_rest, 0, _acc), do: {:error, :trailing_data}

  defp decode_pairs(<<kl::16, vl::32, rest::binary>>, n, acc) when byte_size(rest) >= kl + vl do
    k = binary_part(rest, 0, kl)
    v = binary_part(rest, kl, vl)
    rest = binary_part(rest, kl + vl, byte_size(rest) - kl - vl)

    cond do
      Map.has_key?(acc, k) -> {:error, {:duplicate_key, k}}
      (err = validate_pair(k, v)) != :ok -> err
      true -> decode_pairs(rest, n - 1, Map.put(acc, k, v))
    end
  end

  defp decode_pairs(_rest, _n, _acc), do: {:error, :short_data}
end
