defmodule Mjolnir.Forge.AuditLogTest do
  @moduledoc """
  Append-only JSONL persistence + replay for `Mjolnir.Forge.AuditLog`. Not
  async — the GenServer and `:forge_state_dir` are global singletons.
  """

  use ExUnit.Case, async: false

  alias Mjolnir.Forge.{AuditLog, Events}

  setup do
    n = System.unique_integer([:positive])
    state_dir = Path.join(System.tmp_dir!(), "forge-audit-#{n}")
    File.mkdir_p!(state_dir)

    prev = Application.get_env(:mjolnir, :forge_state_dir)
    Application.put_env(:mjolnir, :forge_state_dir, state_dir)

    on_exit(fn ->
      Application.put_env(:mjolnir, :forge_state_dir, prev)
      _ = File.rm_rf(state_dir)
    end)

    %{state_dir: state_dir}
  end

  defp append(host, type), do: AuditLog.append(Events.new(host: host, type: type))

  test "append stamps a strictly monotonic id" do
    a = append("self", :probe)
    b = append("self", :probe)
    c = append("self", :probe)

    assert is_integer(a.id)
    assert a.id < b.id
    assert b.id < c.id
  end

  test "recent/1 returns events in append order" do
    append("self", :probe)
    append("self", :drift)
    append("self", :apply)

    types = AuditLog.recent(10) |> Enum.map(& &1.type)
    assert types == [:probe, :drift, :apply]
  end

  test "recent/1 takes only the last N" do
    for _ <- 1..5, do: append("self", :probe)
    assert length(AuditLog.recent(2)) == 2
  end

  test "since/1 returns only events after the cursor" do
    a = append("self", :probe)
    b = append("self", :drift)
    c = append("self", :apply)

    after_a = AuditLog.since(a.id) |> Enum.map(& &1.id)
    assert after_a == [b.id, c.id]
  end

  test "since/0-equivalent (cursor 0) returns the whole log" do
    append("self", :probe)
    append("self", :drift)
    assert length(AuditLog.since(0)) == 2
  end

  test "reading a missing log returns []" do
    assert AuditLog.recent(10) == []
    assert AuditLog.since(0) == []
  end

  test "the log file lands under <state_dir>/_events/", %{state_dir: state_dir} do
    append("self", :probe)
    assert AuditLog.path() == Path.join([state_dir, "_events", "audit.jsonl"])
    assert File.exists?(AuditLog.path())
  end

  test "rotation keeps a bounded set of segments and replay crosses them", %{state_dir: state_dir} do
    prev_bytes = Application.get_env(:mjolnir, :forge_audit_max_bytes)
    prev_segments = Application.get_env(:mjolnir, :forge_audit_segments)
    Application.put_env(:mjolnir, :forge_audit_max_bytes, 180)
    Application.put_env(:mjolnir, :forge_audit_segments, 3)

    on_exit(fn ->
      restore_env(:forge_audit_max_bytes, prev_bytes)
      restore_env(:forge_audit_segments, prev_segments)
    end)

    events = for _ <- 1..12, do: append("self", :probe)
    ids = Enum.map(events, & &1.id)
    assert ids == Enum.sort(ids)
    assert length(Enum.uniq(ids)) == 12

    dir = Path.join(state_dir, "_events")
    {:ok, names} = File.ls(dir)
    segments = Enum.filter(names, &String.starts_with?(&1, "audit.jsonl"))
    assert length(segments) <= 3
    assert "audit.jsonl.1" in segments

    replayed = AuditLog.since(0) |> Enum.map(& &1.id)
    assert replayed == Enum.sort(replayed)
    assert List.last(replayed) == List.last(ids)
    assert Enum.all?(replayed, &(&1 in ids))

    recent = AuditLog.recent(4) |> Enum.map(& &1.id)
    assert recent == Enum.take(replayed, -4)

    last = List.last(events)
    GenServer.stop(AuditLog)
    assert wait_for_audit()
    nxt = append("self", :drift)
    assert nxt.id > last.id
    assert Enum.map(AuditLog.since(last.id), & &1.id) == [nxt.id]
  end

  defp restore_env(key, nil), do: Application.delete_env(:mjolnir, key)
  defp restore_env(key, value), do: Application.put_env(:mjolnir, key, value)

  defp wait_for_audit do
    Enum.any?(1..50, fn _ ->
      Process.sleep(20)
      is_pid(Process.whereis(AuditLog))
    end)
  end

  test "persisted lines round-trip back into Event structs (id/type preserved)" do
    a = append("roundtrip", :apply)
    [reloaded] = AuditLog.since(a.id - 1)
    assert reloaded.id == a.id
    assert reloaded.type == :apply
    assert reloaded.host == "roundtrip"
  end
end
