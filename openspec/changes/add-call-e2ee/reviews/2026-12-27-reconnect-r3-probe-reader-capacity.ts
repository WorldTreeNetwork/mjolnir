// Round-3 probe P2 (reconnect proposal r3, P0-2; beads mjolnir-hfnd and its precondition bead).
// Question: can a reader that has seen many epochs it could never open refuse a healthy publisher for good?
//
// Run: copy to clients/call-crypto/p2.test.ts (pinned deps installed) and `bun test ./p2.test.ts`.
// Real pinned DecryptBridge, EncryptBridge, InstancePolicy and @moq/e2ee; in-process origins; the reader's
// clock is manual. No network, browser, relay or codec.
//
// EXPECTED ON main ec874cb9: P2a FAILS (that is the defect); P2b and P2c pass. P2a is written as the gate for
// mjolnir-rurh.9.2.8: green once nothing is bound for an epoch until the connector has returned a remote.
import { test } from "bun:test";
import assert from "node:assert/strict";
import { Origin, Path } from "@moq/net";
import { DecryptBridge, followConnector, type BridgeEvent } from "./bridge.ts";
import { InstancePolicy } from "./reader-policy.ts";
import { LABEL, manualClock, until, world } from "./pinned-support.ts";

const LIMIT = 256; // BRIDGE_LIMITS.probeGenerations (bridge.ts:73)

async function reader(w: Awaited<ReturnType<typeof world>>, clock: ReturnType<typeof manualClock>) {
  const events: BridgeEvent[] = [];
  const state = { reachable: false, connects: 0 };
  const d = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: LABEL, opaque: w.opaque }),
    credential: w.c,
    // The page's connector (page/ports.ts:262-265): no current connection input -> undefined.
    connect: async (epoch, signal) => {
      state.connects++;
      return state.reachable ? followConnector(w.relay, w.abs)(epoch, signal) : undefined;
    },
    local: new Origin.Producer(),
    localPath: Path.from("mirror/p2"),
    now: clock.now,
    timers: clock.timers,
    report: (e) => events.push(e),
  });
  return { d, events, state };
}

const outcome = (e: BridgeEvent) => e.kind === "probe_ended" || e.kind === "probe_refused" || e.kind === "probe_failed" || e.kind === "probe_timeout" || e.kind === "accepted";

/** Offer exactly one epoch, wait for the probe's outcome, take it away again, let the backoff pass. */
async function offer(r: Awaited<ReturnType<typeof reader>>, w: Awaited<ReturnType<typeof world>>, clock: ReturnType<typeof manualClock>, epoch: string, gapMs: number) {
  const n = r.events.length;
  r.d.reconcile([w.rel(epoch)]);
  await until(() => r.events.slice(n).some(outcome), `outcome for ${epoch}`, 6000);
  const kind = r.events.slice(n).find(outcome)!.kind;
  if (kind !== "accepted") r.d.reconcile([]);
  clock.jump(gapMs);
  return kind;
}

async function fill(n: number) {
  const clock = manualClock();
  const w = await world({ clock });
  const r = await reader(w, clock);
  const kinds = new Map<string, number>();
  // Each miss is a REAL epoch from this credential (UUIDv7, strictly increasing): what a page that
  // reconnects with a fresh generation announces. The reader never reaches any of them.
  for (let i = 0; i < n; i++) {
    const k = await offer(r, w, clock, w.c.produce().epoch as string, 5_100);
    kinds.set(k, (kinds.get(k) ?? 0) + 1);
  }
  return { clock, w, r, kinds };
}

test(`P2a ${LIMIT} epochs the reader never reached: a healthy publisher is then accepted`, async () => {
  const { clock, w, r, kinds } = await fill(LIMIT);
  console.log(`P2a misses: ${JSON.stringify([...kinds])}; generations held: ${r.d.load.generations}; connector calls: ${r.state.connects}`);
  const { b, epoch } = await w.startPublisher();
  r.state.reachable = true;
  const first = await offer(r, w, clock, epoch, 61_000);
  // offer() advances the reader's clock AFTER the offer: the second is 61 s after the first, the third one hour after the second.
  const second = first === "accepted" ? first : await offer(r, w, clock, epoch, 3_600_000);
  const third = second === "accepted" ? second : await offer(r, w, clock, epoch, 0);
  console.log(`P2a healthy publisher offered: now=${first}, +61 s=${second}, +1 h 1 min=${third}; connector calls: ${r.state.connects}`);
  try {
    assert.equal(first, "accepted", `first offer: ${first}`);
  } finally {
    await b.retire();
    await r.d.close();
    await w.dec.close();
    clock.stop();
  }
}, 120_000);

test(`P2b ${LIMIT - 1} misses leave room: the same healthy publisher is accepted (boundary)`, async () => {
  const { clock, w, r } = await fill(LIMIT - 1);
  const { b, epoch } = await w.startPublisher();
  r.state.reachable = true;
  const first = await offer(r, w, clock, epoch, 61_000);
  console.log(`P2b after ${LIMIT - 1} misses: ${first}; generations held after: ${r.d.load.generations}`);
  try {
    assert.equal(first, "accepted");
    assert.equal(r.d.load.generations, 0, "acceptance releases every generation below the mark");
  } finally {
    await b.retire();
    await r.d.close();
    await w.dec.close();
    clock.stop();
  }
}, 120_000);

test("P2c control: a reader with no history accepts that publisher", async () => {
  const { clock, w, r } = await fill(0);
  const { b, epoch } = await w.startPublisher();
  r.state.reachable = true;
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
  await b.retire();
  await r.d.close();
  await w.dec.close();
  clock.stop();
}, 30_000);
