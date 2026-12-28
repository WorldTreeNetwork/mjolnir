defmodule Mjolnir.Gateway.Names do
  @moduledoc false

  @doc "A canonical lowercase DNS FQDN: no dot suffix, no uppercase, LDH labels."
  @spec canonical?(term()) :: boolean()
  def canonical?(name) when is_binary(name) do
    name != "" and name == String.downcase(name) and not String.ends_with?(name, ".") and
      not String.starts_with?(name, ".") and byte_size(name) <= 253 and
      String.contains?(name, ".") and
      name |> String.split(".") |> Enum.all?(&label?/1)
  end

  def canonical?(_), do: false

  @spec check(term()) :: :ok | {:error, :invalid_fqdn}
  def check(name) do
    if canonical?(name), do: :ok, else: {:error, :invalid_fqdn}
  end

  defp label?(label) do
    byte_size(label) in 1..63 and label =~ ~r/\A[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\z/
  end
end
