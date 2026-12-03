defmodule Mjolnir.Sites.ServerHeadTest do
  use ExUnit.Case, async: true

  alias Mjolnir.Sites.{HeadRecord, Server}

  defp head(snapshot, sequence) do
    %HeadRecord{
      version: 1,
      identikey_fp: "fp",
      site_name: "blog",
      snapshot_hash: snapshot,
      sequence: sequence,
      created_at: ~U[2026-05-01 00:00:00.000000Z],
      signature: nil
    }
  end

  defp row(snapshot, sequence) do
    %{snapshot_hash: snapshot, sequence: sequence}
  end

  test "an agreeing index hit serves the filesystem envelope" do
    record = head("snap-a", 4)
    assert {:ok, ^record} = Server.resolve_indexed_head({:ok, row("snap-a", 4)}, {:ok, record})
  end

  test "a diverged index still serves the filesystem envelope" do
    record = head("snap-fs", 9)

    assert {:ok, ^record} =
             Server.resolve_indexed_head({:ok, row("snap-index", 3)}, {:ok, record})
  end

  test "an index hit cannot serve a head the filesystem rejects" do
    assert {:error, :no_head} =
             Server.resolve_indexed_head({:ok, row("snap-a", 4)}, {:error, :no_head})

    assert {:error, :bad_head} =
             Server.resolve_indexed_head({:ok, row("snap-a", 4)}, {:error, :bad_head})
  end

  test "a disabled, missing, or failed index falls back to the filesystem" do
    record = head("snap-a", 1)

    for index <- [{:error, :not_indexed}, :not_found, {:error, :index_unavailable}] do
      assert {:ok, ^record} = Server.resolve_indexed_head(index, {:ok, record})
    end

    assert {:error, :no_head} =
             Server.resolve_indexed_head({:error, :not_indexed}, {:error, :no_head})
  end
end
