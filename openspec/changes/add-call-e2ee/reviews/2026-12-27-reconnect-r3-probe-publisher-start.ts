// Round-3 probe P3 (reconnect proposal r3, P0-3).
// Question: what does a publisher factory that never settles do to the page, and does a bounded,
// cancellable attempt (r3 §4.6) release the queue and fence late results?
//
// Run: copy to clients/call-crypto/p3.test.ts (pinned deps installed) and `bun test ./p3.test.ts`.
//   P3a  the REAL CallSession from main ec874cb9 with fake ports: the stall as it is today.
//   P3b  the REAL pinned EncryptBridge: a pending start() is woken by retire() and announces nothing.
//   P3c-g a 60-line MODEL of the attempt gate specified in r3 §4.6. It is a reference for the
//         implementer and for tests T20-T25; it is not product code and nothing imports it.
import { test } from "bun:test";
import assert from "node:assert/strict";
import { Origin, Path } from "@moq/net";
import { EncryptBridge } from "./bridge.ts";
import { Lifetime } from "./call/lifetime.ts";
import { CallSession, type Announcement, type AnnouncementStream, type Attempt, type SessionPorts } from "./call/session.ts";
import { ROOM, cred, follow, sleep } from "./pinned-support.ts";

const tick = () => new Promise<void>((r) => setImmediate(r));
const ticks = async (n: number) => {
  for (let i = 0; i < n; i++) await tick();
};

// ---------------------------------------------------------------- P3a: today's core

test("P3a today: a publisher factory that never settles leaves Join pending for good and Reconnect inert", async () => {
  const states: string[] = [];
  const logs: string[] = [];
  let dials = 0;
  let factoryCalls = 0;
  const transports: { drop(): void }[] = [];
  const stream = (): AnnouncementStream => {
    let wake: ((a: Announcement | undefined) => void) | undefined;
    return { next: () => new Promise((r) => (wake = r)), synced: () => true, onSynced: () => () => {}, close: () => wake?.(undefined) };
  };
  const ports: SessionPorts<number> = {
    caps: () => ({ secure: true, transport: true, videoPublish: true, videoWatch: true, audioPublish: true, audioWatch: true, screen: true }),
    timers: { set: () => 0, clear: () => {} },
    newInput: () => ++dials,
    closeInput: () => {},
    dial: async () => {
      let end!: () => void;
      const closed = new Promise<void>((r) => (end = r));
      transports.push({ drop: end });
      return { close: end, closed };
    },
    announcements: stream,
    reader: () => new Promise(() => {}),
    publisher: () => (factoryCalls++, new Promise(() => {})), // never settles
    acquire: () => new Promise(() => {}),
    video: () => {
      throw new Error("unused");
    },
    audio: () => {
      throw new Error("unused");
    },
    classify: async () => "supported",
    log: (c) => void logs.push(c),
  };
  const s = new CallSession<number>(
    { label: "me", removedLabels: [], relays: ["https://relay.example.test:443"], token: () => "T" },
    { state: (c) => void states.push(c), video: () => {}, audio: () => {}, receive: () => {}, peer: () => {} },
    ports,
  );
  let joinSettled: boolean | "pending" = "pending";
  const join = s.join();
  void join.then((ok) => (joinSettled = ok));
  await ticks(200);
  const click1 = s.reconnect();
  await ticks(50);
  const afterClick = { dials, factoryCalls, states: [...states] };
  // The relay drops the connection while the factory is still out.
  transports[0].drop();
  await ticks(50);
  const click2 = s.reconnect();
  let click2Settled: boolean | "pending" = "pending";
  void click2.then((ok) => (click2Settled = ok));
  await ticks(200);
  console.log(`P3a states: ${states.join(" > ")}; join(): ${joinSettled}; dials: ${dials}; factory calls: ${factoryCalls}; Reconnect after the drop: ${click2Settled}; same promise as join(): ${click1 === join && click2 === join}`);
  assert.equal(joinSettled, "pending", "join() never settles");
  assert.ok(!states.includes("publish_failed"), "publish_failed is never shown");
  assert.deepEqual(afterClick, { dials: 1, factoryCalls: 1, states: ["connecting", "connected"] }, "Reconnect while the factory is out does nothing");
  assert.equal(dials, 1, "Reconnect after the drop does not dial");
  assert.equal(click2Settled, "pending");
  await s.leave();
});

// ---------------------------------------------------------------- P3b: the real bridge can be cancelled

test("P3b real EncryptBridge: start() with no local broadcast never settles; retire() wakes it and nothing is announced", async () => {
  const relay = new Origin.Producer();
  const local = new Origin.Producer();
  const c = cred();
  const generation = c.produce();
  const path = Path.join(ROOM, Path.from(`alice/${String(await c.path("call"))}/${generation.epoch}`));
  const b = new EncryptBridge({ local, localPath: Path.from("local/never"), relay, path, generation, refreshMs: 50 });
  let settled = false;
  const started = b.start().then(() => (settled = true));
  await sleep(300);
  const before = settled;
  const retired = b.retire();
  await Promise.race([started, sleep(500)]);
  await retired;
  const announced = await follow(relay, path, 200);
  console.log(`P3b start() settled after 300 ms: ${before}; after retire(): ${settled}; announced on the relay origin: ${announced !== undefined}`);
  assert.equal(before, false);
  assert.equal(settled, true);
  assert.equal(announced, undefined);
});

// ---------------------------------------------------------------- P3c-g: the gate of r3 §4.6 (model)

type Outcome = "ready" | "failed" | "cancelled";
type Phase = "idle" | "starting" | "ready" | "failed" | "closed";
const PUBLISH_START_MS = 10_000;

class Clock {
  at = 0;
  #due = new Set<{ at: number; fn: () => void }>();
  set = (fn: () => void, ms: number) => {
    const t = { at: this.at + ms, fn };
    this.#due.add(t);
    return t as unknown;
  };
  clear = (t: unknown) => void this.#due.delete(t as { at: number; fn: () => void });
  advance(ms: number) {
    this.at += ms;
    for (const t of [...this.#due]) if (t.at <= this.at && this.#due.delete(t)) t.fn();
  }
  get pending() {
    return this.#due.size;
  }
}

/** One producing generation at a time; every start is a bounded attempt with its own authority. */
class PublishGate<G> {
  phase: Phase = "idle";
  current: G | undefined;
  readonly log: string[] = [];
  #n = 0;
  #pending: { n: number; life: Lifetime; timer: unknown; settle(o: Outcome): void; promise: Promise<Outcome> } | undefined;
  #life: Lifetime | undefined;
  constructor(readonly o: { factory(at: { life: Lifetime; n: number }): Promise<G>; clock: Clock }) {}

  /** Coalesced: callers during one attempt share its outcome. Never waits on anything but this attempt. */
  start(): Promise<Outcome> {
    if (this.phase === "closed") return Promise.resolve("cancelled");
    if (this.#pending) return this.#pending.promise;
    if (this.phase === "ready") return Promise.resolve("ready");
    const n = ++this.#n;
    const life = new Lifetime();
    let settle!: (o: Outcome) => void;
    const promise = new Promise<Outcome>((r) => (settle = r));
    const timer = this.o.clock.set(() => this.#end(n, "failed", "timeout"), PUBLISH_START_MS);
    this.#pending = { n, life, timer, settle, promise };
    this.phase = "starting";
    this.o.factory({ life, n }).then(
      (g) => {
        // Fence: the attempt must still be the pending one and its authority open, checked in the same step as the install.
        if (this.#pending?.n !== n || life.closed) return void this.log.push(`late result of attempt ${n} ignored`);
        this.o.clock.clear(timer);
        this.#pending = undefined;
        this.#life = life;
        this.current = g;
        this.phase = "ready";
        this.log.push(`ready ${n}`);
        settle("ready");
      },
      () => this.#end(n, "failed", "error"),
    );
    return promise;
  }

  #end(n: number, outcome: Outcome, why: string) {
    const p = this.#pending;
    if (!p || p.n !== n) return;
    this.#pending = undefined; // the queue is free BEFORE anything else runs
    this.o.clock.clear(p.timer);
    p.life.close(); // synchronous: authority gone, the adapter's registered releases (bridge.retire) run now
    if (this.phase !== "closed") this.phase = outcome === "failed" ? "failed" : "idle";
    this.log.push(`${outcome === "failed" ? "publish_failed" : "cancelled"} ${n} (${why})`);
    p.settle(outcome);
  }

  /** Loss, replacement by a new connection, supersession. Synchronous; awaits nothing. */
  invalidate(why: string) {
    if (this.phase === "closed") return;
    if (this.#pending) this.#end(this.#pending.n, "cancelled", why);
    this.#life?.close();
    this.#life = undefined;
    this.current = undefined;
    this.phase = "idle";
  }

  /** Leave. */
  close() {
    this.invalidate("leave");
    this.phase = "closed";
  }
}

/** A compliant factory under test control: the resource is owned by the attempt the moment it exists. */
function rig() {
  const clock = new Clock();
  const calls: { n: number; life: Lifetime; resolve(): void; reject(): void }[] = [];
  const released: number[] = [];
  const announced: number[] = [];
  const gate = new PublishGate<{ n: number }>({
    clock,
    factory: ({ life, n }) =>
      new Promise((resolve, reject) => {
        calls.push({
          n,
          life,
          reject: () => reject(new Error("factory")),
          resolve: () => {
            // Adapter rule (r3 §4.6): check authority after every await and BEFORE the announcement.
            if (life.adopt(() => released.push(n)) === undefined) return reject(new Error("cancelled"));
            announced.push(n);
            resolve({ n });
          },
        });
      }),
  });
  return { clock, calls, released, announced, gate };
}

test("P3c model: a factory that never settles times out, shows publish_failed, and the next start runs", async () => {
  const r = rig();
  const first = r.gate.start();
  r.clock.advance(PUBLISH_START_MS - 1);
  assert.equal(r.gate.phase, "starting");
  r.clock.advance(1);
  assert.equal(r.gate.phase, "failed"); // synchronous with the timer
  assert.equal(await first, "failed");
  assert.equal(r.calls[0].life.closed, true, "the timed-out attempt's authority is closed");
  const second = r.gate.start(); // the Reconnect button, or the next round
  assert.equal(r.calls.length, 2, "the stalled factory does not block a second call");
  r.calls[1].resolve();
  assert.equal(await second, "ready");
  // The first factory finally comes back, after the second is live.
  r.calls[0].resolve();
  await tick();
  assert.deepEqual(r.announced, [2], "the late attempt announced nothing");
  assert.deepEqual(r.released, [1], "and what it built was released at once");
  assert.equal(r.gate.current?.n, 2);
  assert.equal(r.clock.pending, 0, "no timer left behind");
  console.log(`P3c ${r.gate.log.join("; ")}`);
});

test("P3d model: a loss during the start cancels it in the same step; late success across two reconnects is disposed", async () => {
  const r = rig();
  const a = r.gate.start();
  r.gate.invalidate("loss"); // connection 1 lost while the factory is out
  assert.equal(r.gate.phase, "idle");
  assert.equal(r.clock.pending, 0);
  assert.equal(await a, "cancelled"); // join() gets a settled watching-only outcome, not a hang
  const b = r.gate.start(); // connection 2
  r.gate.invalidate("loss"); // lost too
  assert.equal(await b, "cancelled");
  const c = r.gate.start(); // connection 3
  r.calls[2].resolve();
  assert.equal(await c, "ready");
  r.calls[0].resolve(); // attempt 1 succeeds now, two reconnects later
  r.calls[1].resolve();
  await tick();
  assert.deepEqual(r.announced, [3]);
  assert.deepEqual(r.released.sort(), [1, 2]);
  assert.equal(r.gate.current?.n, 3);
  console.log(`P3d ${r.gate.log.join("; ")}`);
});

test("P3e model: duplicate starts share one attempt; a rejecting factory fails once", async () => {
  const r = rig();
  const [a, b, c] = [r.gate.start(), r.gate.start(), r.gate.start()];
  assert.equal(r.calls.length, 1);
  assert.ok(a === b && b === c);
  r.calls[0].reject();
  assert.equal(await a, "failed");
  assert.equal(r.gate.log.filter((l) => l.startsWith("publish_failed")).length, 1);
  assert.equal(r.clock.pending, 0);
});

test("P3f model: Leave during a start settles it, later starts do nothing, the late result is released", async () => {
  const r = rig();
  const a = r.gate.start();
  r.gate.close();
  assert.equal(await a, "cancelled");
  assert.equal(await r.gate.start(), "cancelled");
  assert.equal(r.calls.length, 1, "no factory call after Leave");
  r.calls[0].resolve();
  await tick();
  assert.deepEqual(r.announced, []);
  assert.deepEqual(r.released, [1]);
  assert.equal(r.gate.phase, "closed");
});

test("P3g model: a loss after ready retires the generation; the timeout of a finished attempt cannot fire", async () => {
  const r = rig();
  const a = r.gate.start();
  r.calls[0].resolve();
  assert.equal(await a, "ready");
  r.clock.advance(PUBLISH_START_MS * 2);
  assert.equal(r.gate.phase, "ready");
  r.gate.invalidate("loss");
  assert.deepEqual(r.released, [1]);
  assert.equal(r.gate.current, undefined);
  assert.equal(r.gate.phase, "idle");
});
