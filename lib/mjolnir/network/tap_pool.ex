defmodule Mjolnir.Network.TapPool do
  @moduledoc """
  A bounded stock of unused, down TAPs with proxy ARP enabled and no guest route.
  Only the producer uses the staging name. A kernel rename publishes a ready
  slot, and a second rename assigns it exclusively to a VM under its usual
  name. VM teardown deletes the device. No used TAP enters the pool.
  """
  use GenServer
  alias Mjolnir.Network
  require Logger

  def start_link(_opts), do: GenServer.start_link(__MODULE__, [], name: __MODULE__)

  def checkout(name) do
    size = Application.get_env(:mjolnir, :tap_pool_size, 0)

    if size > 0 and Process.whereis(__MODULE__) != nil do
      # Spread bursts over available slots. If another caller wins a rename,
      # try the remaining slots, then let the caller provision a fresh TAP.
      start = :erlang.phash2(name, size)

      Enum.any?(0..(size - 1), fn offset ->
        slot = slot_name(rem(start + offset, size))

        # ip resolves the name to an ifindex before issuing RTM_NEWLINK.
        # Two simultaneous ip processes could both rename that same ifindex.
        if exists?(slot) and
             with_slot(
               slot,
               fn -> exists?(slot) and Network.claim_idle_tap(slot, name) == :ok end,
               0
             ) == true do
          GenServer.cast(__MODULE__, {:refill, slot})
          true
        else
          false
        end
      end)
    else
      false
    end
  end

  @impl true
  def init(_) do
    size = Application.get_env(:mjolnir, :tap_pool_size, 0)
    slots = for i <- 0..(size - 1)//1, do: slot_name(i)
    {:ok, slots, {:continue, :start}}
  end

  @impl true
  def handle_continue(:start, slots) do
    # The reserved '~' suffix cannot occur in a VM ID. Remove leftovers even
    # after a controller crash or a configuration change to a smaller pool.
    prefix = Network.tap_prefix() <> "~"

    leftovers = [prefix <> "new" | Enum.map(0..63, &slot_name/1)]

    Enum.each(Enum.filter(leftovers, &exists?/1), fn slot ->
      with_slot(slot, fn -> if exists?(slot), do: Network.discard_tap(slot) end, :infinity)
    end)

    handle_info(:fill, slots)
  end

  @impl true
  def handle_info(:fill, slots) do
    Enum.each(slots, &fill/1)
    # Repair missed notifications (for example a caller killed just after rename).
    if slots != [], do: Process.send_after(self(), :fill, 5_000)
    {:noreply, slots}
  end

  @impl true
  def handle_cast({:refill, slot}, slots) do
    if slot in slots, do: fill(slot)
    {:noreply, slots}
  end

  defp fill(slot) do
    unless exists?(slot) do
      case Network.prepare_idle_tap(Network.tap_prefix() <> "~new", slot) do
        :ok -> :ok
        {:error, reason} -> Logger.warning("Cannot prepare idle TAP #{slot}: #{inspect(reason)}")
      end
    end
  end

  defp with_slot(slot, fun, retries) do
    :global.trans({{__MODULE__, slot}, self()}, fun, [node()], retries)
  end

  defp slot_name(i), do: Network.tap_prefix() <> "~" <> Integer.to_string(i)
  defp exists?(name), do: File.dir?("/proc/sys/net/ipv4/conf/" <> name)
end
