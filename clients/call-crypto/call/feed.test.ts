// Reconnect r3 step S3: call/feed.ts with fakes (§6 T17, gate F4 of §7a). Every test says what
// must make it fail; call/feed.mutants.test.mjs makes each of those changes and checks that it does.
// No bridge, network, browser or relay: the readers are fakes that record what they were asked,
// the timers are a manual clock, and a feed's events and its loss are dispatched by the test.
import { test } from "node:test";
import assert from "node:assert/strict";
import { EPOCH_RE, FEED_LIMITS, Feed, Opaques, Readers, collect, type FeedLimits, type FeedReader, type ReconcileResult } from "./feed.ts";
import type { Announcement, AnnouncementStream } from "./session.ts";

/** A manual clock: timers fire only in `advance`, in the order of their times. */
function clock() {
  let now = 0;
  let seq = 0;
  const due = new Map<number, { at: number; fn: () => void }>();
  return {
    timers: {
      set: (fn: () => void, ms: number): unknown => (due.set(++seq, { at: now + ms, fn }), seq),
      clear: (id: unknown): void => void due.delete(id as number),
    },
    get pending() {
      return due.size;
    },
    advance(ms: number) {
      const end = now + ms;
      for (;;) {
        let next: [number, { at: number; fn: () => void }] | undefined;
        for (const e of due) if (e[1].at <= end && (!next || e[1].at < next[1].at)) next = e;
        if (!next) break;
        now = next[1].at;
        due.delete(next[0]);
        next[1].fn();
      }
      now = end;
    },
  };
}
/** Let every promise continuation that is ready run. */
const settle = () => new Promise<void>((r) => setImmediate(r));
const opaqueOf = (label: string) => `${label}${"0".repeat(22)}`.slice(0, 22);
const E = (n: number) => `0190${n.toString(16).padStart(4, "0")}-0000-7000-8000-000000000000`;
const P = (label: string, n: number, opaque = opaqueOf(label)) => `${label}/${opaque}/${E(n)}`;

/** One world: a session's opaques and readers, fake readers and a fake factory. */
function world(o: { limits?: Partial<FeedLimits>; derive?: (label: string) => Promise<string>; removed?: string[]; skip?: string } = {}) {
  const c = clock();
  const limits = { ...FEED_LIMITS, ...o.limits } as FeedLimits;
  const log: string[] = [];
  const derived: string[] = [];
  const opaques = new Opaques((label) => (derived.push(label), (o.derive ?? (async (l) => opaqueOf(l)))(label)), c.timers, limits);
  /** What the next reconciles of a label answer; "complete" when nothing is queued. */
  const answers = new Map<string, ReconcileResult[]>();
  let made = 0;
  const reader = (label: string): FeedReader & { id: number } => {
    const id = ++made;
    return {
      id,
      reconcile: (set) => {
        const answer = answers.get(label)?.shift() ?? "complete";
        log.push(`reconcile ${label}#${id} [${set.map((p) => parseInt(p.split("/")[2]!.slice(4, 8), 16)).join(",")}] ${answer}`);
        return answer;
      },
      offline: () => void log.push(`offline ${label}#${id}`),
      release: () => void log.push(`release ${label}#${id}`),
    };
  };
  const builds: { label: string; signal: AbortSignal; ok: () => void; fail: () => void }[] = [];
  /** How a label's factory behaves: "ok" builds at once, "fail" rejects at once, "hold" waits for the test. */
  const mode = new Map<string, "ok" | "fail" | "hold">();
  const readers = new Readers({
    timers: c.timers,
    limits,
    skip: (label) => label === o.skip,
    build: (label, signal) =>
      new Promise<FeedReader>((res, rej) => {
        const b = { label, signal, ok: () => res(reader(label)), fail: () => rej(new Error("factory failed")) };
        builds.push(b);
        const m = mode.get(label) ?? "ok";
        if (m === "ok") b.ok();
        if (m === "fail") b.fail();
      }),
  });
  const ends: string[] = [];
  const feed = () => new Feed({ opaques, removed: (label) => (o.removed ?? []).includes(label), limits, onEnd: (why) => void ends.push(why) });
  const take = () => log.splice(0);
  const built = (label: string) => builds.filter((b) => b.label === label).length;
  return { c, limits, log, take, derived, opaques, answers, builds, built, mode, readers, feed, ends };
}
/** A feed with `paths` announced, their labels derived, and the initial set drained. */
async function synced(w: ReturnType<typeof world>, ...paths: string[]) {
  const f = w.feed();
  for (const p of paths) f.offer(p, true);
  w.c.advance(0);
  await settle();
  f.markSynced();
  return f;
}

// ---- F1: which paths count ----

test("T17 F1 a path counts only with three segments, a canonical label that is not removed, the label's own opaque segment and a valid epoch; nothing else reaches a reader or builds one", async () => {
  const w = world({ removed: ["gone"] });
  const f = w.feed();
  const good = P("alice", 2);
  const not: unknown[] = [
    P("alice", 1, "x".repeat(22)), // another opaque segment under the label
    "alice/" + opaqueOf("alice"), // two segments
    good + "/extra", // four
    P("al ice", 1), // a label outside the canonical form
    P("a".repeat(65), 1),
    P("gone", 1), // a removed label
    `alice/${opaqueOf("alice")}/not-an-epoch`,
    `alice/${opaqueOf("alice")}/0190abcd-0000-4000-8000-000000000000`, // not a version 7 id
    `alice/short/${E(3)}`, // an opaque segment of the wrong shape
    "", "alice", undefined, null, 7, {}, ["alice"],
  ];
  for (const p of not) f.offer(p, true);
  f.offer(good, true);
  w.c.advance(0);
  await settle();
  f.markSynced();
  assert.deepEqual(f.labels(), ["alice"]);
  assert.deepEqual(f.paths("alice"), [good], "the wrong opaque segment is not counted");
  assert.deepEqual(f.paths("gone"), []);
  assert.deepEqual(w.derived, ["alice"], "nothing is derived for a label that cannot count");
  assert.equal(w.readers.install(f), true);
  await settle();
  assert.deepEqual(w.builds.map((b) => b.label), ["alice"]);
  assert.deepEqual(w.take(), ["reconcile alice#1 [2] complete"]);
  // The same once the label's segment is known: another segment under it changes nothing.
  f.offer(P("alice", 7, "x".repeat(22)), true);
  assert.deepEqual(f.paths("alice"), [good]);
  assert.deepEqual(w.take(), []);
  // A label whose only paths carry another opaque segment has no set and gets no reader.
  f.offer(P("mallory", 1, "y".repeat(22)), true);
  w.c.advance(0);
  await settle();
  assert.deepEqual(f.paths("mallory"), []);
  assert.deepEqual(w.builds.map((b) => b.label), ["alice"]);
  assert.equal(EPOCH_RE.test(E(1)), true);
});

test("T17 F1 while a label's opaque is being derived the latest availability is kept, withdrawals included; the answer of a derivation is not taken by a feed that is closed or over", async () => {
  let release: ((v: string) => void) | undefined;
  const w = world({ derive: (label) => new Promise<string>((res) => (release = () => res(opaqueOf(label)))) });
  const f = w.feed();
  const seen: string[] = [];
  f.watch((label) => void seen.push(`${label}:${f.paths(label).length}`));
  f.offer(P("bob", 1), true);
  f.offer(P("bob", 2), true);
  f.offer(P("bob", 1), false); // withdrawn while the derivation is out
  f.offer(P("bob", 3), true);
  f.offer(P("bob", 4, "z".repeat(22)), true); // another segment, kept until the label's own is known
  assert.deepEqual(f.paths("bob"), [], "nothing counts before the segment is known");
  assert.deepEqual(w.derived, ["bob"], "one derivation for the label, whatever arrives meanwhile");
  release!("");
  await settle();
  assert.deepEqual(f.paths("bob"), [P("bob", 2), P("bob", 3)]);
  assert.deepEqual(seen, ["bob:2"], "one change, when the answer came");
  // Everything withdrawn during the derivation: no set, and no reader.
  const w2 = world({ derive: (label) => new Promise<string>((res) => (release = () => res(opaqueOf(label)))) });
  const g = await synced(w2);
  w2.readers.install(g);
  g.offer(P("carol", 1), true);
  g.offer(P("carol", 1), false);
  release!("");
  await settle();
  assert.deepEqual(g.labels(), []);
  assert.deepEqual(w2.builds, []);
  // A closed feed takes no answer: the fence by feed identity.
  const h = w2.feed();
  const told: string[] = [];
  h.watch((label) => void told.push(label));
  h.offer(P("dave", 1), true);
  h.close();
  release!("");
  await settle();
  assert.deepEqual(told, []);
  assert.deepEqual(h.paths("dave"), []);
  assert.equal(w2.opaques.get("dave"), opaqueOf("dave"), "the segment itself is the session's and is kept");
});

test("T17 F1 derivations are bounded and time out: at most eight are outstanding, a label is answered or given up after 10 s, a slot is held until its call settles, and the label's next announcement asks again", async () => {
  const held = new Map<string, (v: string) => void>();
  const w = world({ derive: (label) => new Promise<string>((res) => held.set(label, res)) });
  const f = w.feed();
  for (let i = 0; i < 12; i++) f.offer(P(`p${i}`, 1), true);
  assert.equal(w.opaques.outstanding, 8);
  assert.deepEqual(w.derived, ["p0", "p1", "p2", "p3", "p4", "p5", "p6", "p7"]);
  held.get("p0")!(opaqueOf("p0"));
  await settle();
  assert.deepEqual(f.labels(), ["p0"]);
  assert.deepEqual(w.derived.at(-1), "p8", "a freed slot goes to the next label that waits");
  w.c.advance(w.limits.deriveMs - 1);
  assert.equal(w.c.pending > 0, true);
  w.c.advance(1);
  await settle();
  assert.equal(w.c.pending, 0, "every label that waited was given up at 10 s");
  assert.equal(w.opaques.outstanding, 8, "and the calls that never settled still hold their slots");
  assert.deepEqual(f.labels(), ["p0"]);
  // p1 settles late: its segment is the session's. Its next announcement is counted at once.
  held.get("p1")!(opaqueOf("p1"));
  await settle();
  assert.deepEqual(f.paths("p1"), [], "the late answer is not applied to a label that had given up");
  f.offer(P("p1", 2), true);
  w.c.advance(0);
  await settle();
  assert.deepEqual(f.paths("p1"), [P("p1", 1), P("p1", 2)], "what was kept, and the new path");
  // A derivation that answers something that is not a segment is a failure, not a segment.
  const bad = world({ derive: async () => "not a segment" });
  const g = bad.feed();
  g.offer(P("erin", 1), true);
  await settle();
  assert.deepEqual(g.paths("erin"), []);
  assert.equal(bad.opaques.get("erin"), undefined);
});

test("T17 bounds: a feed collects at most 256 labels and 512 active paths a label, letting the least epochs go, and counts what it did not keep", async () => {
  const w = world({ limits: { labels: 3, pathsPerLabel: 4 } });
  const f = w.feed();
  for (const l of ["a", "b", "c", "d"]) f.offer(P(l, 1), true);
  await settle();
  assert.deepEqual(f.labels(), ["a", "b", "c"]);
  assert.equal(f.dropped, 1);
  for (const n of [5, 3, 9, 7, 2, 8]) f.offer(P("a", n), true);
  assert.deepEqual(f.paths("a"), [P("a", 5), P("a", 7), P("a", 8), P("a", 9)], "the four greatest epochs");
  assert.equal(f.dropped, 4);
  // A label with nothing active gives its place back.
  f.offer(P("b", 1), false);
  f.offer(P("d", 1), true);
  await settle();
  assert.deepEqual(f.labels(), ["a", "c", "d"]);
});

// ---- F2: the full set, at install and on every change ----

test("T17 F2 at install every reader is reconciled from the new feed's full set, an empty one included, and a quiet label needs no further announcement; every change reconciles that label from its full set", async () => {
  const w = world();
  const a = await synced(w, P("alice", 1), P("alice", 2), P("bob", 1));
  assert.equal(w.readers.install(a), true);
  await settle();
  assert.deepEqual(w.take().sort(), ["reconcile alice#1 [1,2] complete", "reconcile bob#2 [1] complete"]);
  // A change: the whole set of that label, not the one path.
  a.offer(P("alice", 3), true);
  assert.deepEqual(w.take(), ["reconcile alice#1 [1,2,3] complete"]);
  a.offer(P("alice", 1), false);
  assert.deepEqual(w.take(), ["reconcile alice#1 [2,3] complete"]);
  a.offer(P("alice", 3), true); // announced again: nothing changed
  assert.deepEqual(w.take(), []);
  // The loss, then a new connection on which bob is quiet and alice is absent.
  w.readers.cut();
  assert.deepEqual(w.take().sort(), ["offline alice#1", "offline bob#2"]);
  const b = await synced(w, P("bob", 1));
  assert.equal(w.readers.install(b), true);
  assert.deepEqual(w.take().sort(), ["reconcile alice#1 [] complete", "reconcile bob#2 [1] complete"], "no offline: the readers were cut already; alice gets the empty set");
  assert.equal(w.builds.length, 2, "and nobody is rebuilt");
});

test("T17 F2 a late peer gets a reader when its label first counts, reconciled once from the full set it has when the reader is ready; a pending factory for one label does not delay another", async () => {
  const w = world();
  const a = await synced(w, P("alice", 1));
  w.readers.install(a);
  await settle();
  w.take();
  w.mode.set("bob", "hold");
  a.offer(P("bob", 1), true);
  await settle();
  a.offer(P("bob", 2), true);
  a.offer(P("carol", 1), true);
  await settle();
  assert.deepEqual(w.take(), ["reconcile carol#2 [1] complete"], "carol is fed while bob's factory is pending");
  assert.equal(w.built("bob"), 1, "one factory call for bob, whatever arrived meanwhile");
  w.builds.find((b) => b.label === "bob")!.ok();
  await settle();
  assert.deepEqual(w.take(), ["reconcile bob#3 [1,2] complete"]);
});

test("T17 the own label is not given a reader here, and the feed still collects its paths for the self reader", async () => {
  const w = world({ skip: "me" });
  const a = await synced(w, P("me", 5), P("alice", 1));
  w.readers.install(a);
  await settle();
  a.offer(P("me", 6), true);
  assert.deepEqual(w.builds.map((b) => b.label), ["alice"]);
  assert.deepEqual(a.paths("me"), [P("me", 5), P("me", 6)]);
});

// ---- F4: the timed rebuild ----

test("T17 F4 a reader factory rejects and no further announcement arrives: the label is rebuilt after 10 s, once; a second failure waits for the next install", async () => {
  const w = world();
  w.mode.set("alice", "fail");
  const a = await synced(w, P("alice", 1), P("bob", 1));
  w.readers.install(a);
  await settle();
  assert.deepEqual(w.take(), ["reconcile bob#1 [1] complete"], "the label beside it is served");
  assert.deepEqual(w.readers.view().find((v) => v.label === "alice"), { label: "alice", phase: "failed", unreconciled: false, waiting: true });
  assert.equal(w.built("alice"), 1);
  w.c.advance(w.limits.retryMs - 1);
  await settle();
  assert.equal(w.built("alice"), 1, "not before 10 s");
  w.mode.set("alice", "ok");
  w.c.advance(1);
  await settle();
  assert.equal(w.built("alice"), 2, "at 10 s, with no event");
  assert.deepEqual(w.take(), ["reconcile alice#2 [1] complete"]);
  assert.equal(w.c.pending, 0);

  // Twice in a row: nothing more until the next install.
  const v = world();
  v.mode.set("alice", "fail");
  const f1 = await synced(v, P("alice", 1));
  v.readers.install(f1);
  await settle();
  v.c.advance(v.limits.retryMs);
  await settle();
  assert.equal(v.built("alice"), 2);
  v.c.advance(600_000);
  await settle();
  f1.offer(P("alice", 2), true);
  await settle();
  assert.equal(v.built("alice"), 2, "no third call, not for time and not for an announcement");
  assert.equal(v.c.pending, 0);
  v.readers.cut();
  const f2 = await synced(v, P("alice", 2));
  v.readers.install(f2);
  await settle();
  assert.equal(v.built("alice"), 3, "the next install builds it again, at once");
  // It fails again, and has its one timed rebuild under this install too.
  v.mode.set("alice", "ok");
  v.c.advance(v.limits.retryMs - 1);
  await settle();
  assert.equal(v.built("alice"), 3);
  v.c.advance(1);
  await settle();
  assert.equal(v.built("alice"), 4);
  assert.deepEqual(v.take(), ["reconcile alice#1 [2] complete"]);
});

test("T17 F4 a factory that never settles is given up at 10 s with its signal aborted, rebuilt 10 s later, and its late result is released and never used; a healthy label beside it is not held up", async () => {
  const w = world();
  w.mode.set("alice", "hold");
  const a = await synced(w, P("alice", 1), P("bob", 1));
  w.readers.install(a);
  await settle();
  assert.deepEqual(w.take(), ["reconcile bob#1 [1] complete"]);
  const first = w.builds.find((b) => b.label === "alice")!;
  w.c.advance(w.limits.factoryMs - 1);
  assert.equal(first.signal.aborted, false);
  w.c.advance(1);
  assert.equal(first.signal.aborted, true, "the limit aborts the factory");
  assert.equal(w.readers.view().find((v) => v.label === "alice")!.phase, "failed");
  w.c.advance(w.limits.retryMs);
  await settle();
  assert.equal(w.built("alice"), 2);
  w.builds.filter((b) => b.label === "alice")[1]!.ok();
  await settle();
  assert.deepEqual(w.take(), ["reconcile alice#2 [1] complete"]);
  // The first factory answers at last.
  first.ok();
  await settle();
  assert.deepEqual(w.take(), ["release alice#3"], "released, not reconciled");
  assert.equal(w.readers.view().find((v) => v.label === "alice")!.phase, "ready");
});

test("T17 F4 the timed rebuild is for a label that is still in the set: withdrawn before the 10 s, it is not rebuilt, and when it is announced again it gets its one rebuild 10 s after that", async () => {
  const w = world();
  w.mode.set("alice", "fail");
  const a = await synced(w, P("alice", 1));
  w.readers.install(a);
  await settle();
  a.offer(P("alice", 1), false);
  w.c.advance(w.limits.retryMs);
  await settle();
  assert.equal(w.built("alice"), 1);
  a.offer(P("alice", 2), true);
  await settle();
  assert.equal(w.built("alice"), 1, "not at the announcement");
  w.mode.set("alice", "ok");
  w.c.advance(w.limits.retryMs);
  await settle();
  assert.equal(w.built("alice"), 2);
  assert.deepEqual(w.take(), ["reconcile alice#1 [2] complete"]);
});

// ---- F3, F4: an incomplete answer ----

test("T17 F3 an incomplete reconcile marks the label unreconciled and is offered again after 10 s with no event, from the full set as it is then; when the overflow has cleared the label is reconciled, on the same reader", async () => {
  const w = world();
  w.answers.set("alice", ["incomplete", "incomplete"]);
  const a = await synced(w, P("alice", 1), P("bob", 1));
  w.readers.install(a);
  await settle();
  assert.deepEqual(w.take().sort(), ["reconcile alice#1 [1] incomplete", "reconcile bob#2 [1] complete"]);
  assert.deepEqual(w.readers.view().find((v) => v.label === "alice"), { label: "alice", phase: "ready", unreconciled: true, waiting: true });
  assert.deepEqual(w.readers.view().find((v) => v.label === "bob"), { label: "bob", phase: "ready", unreconciled: false, waiting: false });
  w.c.advance(w.limits.retryMs - 1);
  assert.deepEqual(w.take(), []);
  w.c.advance(1);
  assert.deepEqual(w.take(), ["reconcile alice#1 [1] incomplete"], "offered again at 10 s");
  w.c.advance(w.limits.retryMs);
  assert.deepEqual(w.take(), ["reconcile alice#1 [1] complete"], "and again, until the reader has room: capacity returning is told to nobody");
  assert.equal(w.readers.view().find((v) => v.label === "alice")!.unreconciled, false);
  assert.equal(w.c.pending, 0, "a reconciled label has no timer");
  assert.equal(w.built("alice"), 1, "the reader was never rebuilt: its policy keeps its history");
  // A change while unreconciled offers the full set at once, and the wait starts over.
  w.answers.set("alice", ["incomplete", "complete"]);
  a.offer(P("alice", 2), true);
  assert.deepEqual(w.take(), ["reconcile alice#1 [1,2] incomplete"]);
  w.c.advance(w.limits.retryMs - 1);
  a.offer(P("alice", 3), true);
  assert.deepEqual(w.take(), ["reconcile alice#1 [1,2,3] complete"]);
  assert.equal(w.c.pending, 0);
});

test("T17 a reader that throws from reconcile is left unreconciled and offered again, and the readers after it are still served", async () => {
  const w = world();
  const a = await synced(w, P("alice", 1), P("bob", 1));
  w.readers.install(a);
  await settle();
  w.take();
  let thrown = 0;
  const b = w.feed();
  b.offer(P("alice", 1), true);
  b.offer(P("bob", 2), true);
  b.markSynced();
  // alice's reader throws on its next reconcile.
  w.answers.set("alice", [new Proxy({}, { get: () => { thrown++; throw new Error("reader failed"); } }) as unknown as ReconcileResult]);
  w.readers.install(b);
  const got = w.take();
  assert.ok(got.includes("reconcile bob#2 [2] complete"), `bob is served: ${got}`);
  assert.equal(thrown > 0, true);
  assert.equal(w.readers.view().find((v) => v.label === "alice")!.unreconciled, true);
});

// ---- F5 and the fence ----

test("T17 F5 a feed that ends is a loss, reported once to its owner; a feed that fails likewise; nothing is reported by a closed feed, and an ended feed is not installed", async () => {
  const w = world();
  const a = await synced(w, P("alice", 1));
  w.readers.install(a);
  await settle();
  w.take();
  a.end("ended");
  a.end("failed");
  assert.deepEqual(w.ends, ["ended"]);
  assert.equal(a.ended, "ended");
  a.offer(P("alice", 2), true);
  assert.deepEqual(w.take(), [], "an announcement after the end is not taken");
  // The owner's loss step: the feed is closed and the readers cut.
  a.close();
  w.readers.cut();
  assert.deepEqual(w.take(), ["offline alice#1"]);
  const b = await synced(w, P("alice", 2));
  b.end("failed");
  assert.equal(w.readers.install(b), false, "a feed that is over is not installed");
  const c = w.feed();
  c.offer(P("alice", 2), true);
  assert.equal(w.readers.install(c), false, "nor one whose initial set is not drained");
  c.close();
  c.end("ended");
  assert.deepEqual(w.ends, ["ended", "failed"]);
  assert.equal(w.readers.install(c), false);
  assert.deepEqual(w.take(), []);
});

test("T17 collect(): the adapter's stream is read in order into the feed, the initial set's end is taken from the stream, a stream that ends is `ended` and one that throws is `failed`, and closing the feed closes the stream", async () => {
  const stream = () => {
    const queue: (Announcement | undefined | Error)[] = [];
    let wake: (() => void) | undefined;
    let isSynced = false;
    const listeners = new Set<() => void>();
    const s = {
      closed: 0,
      push: (x: Announcement | undefined | Error) => (queue.push(x), wake?.()),
      sync: () => ((isSynced = true), listeners.forEach((fn) => fn())),
      stream: {
        next: async () => {
          while (queue.length === 0) await new Promise<void>((r) => (wake = r));
          const x = queue.shift();
          if (x instanceof Error) throw x;
          return x;
        },
        synced: () => isSynced,
        onSynced: (fn: () => void) => (listeners.add(fn), () => void listeners.delete(fn)),
        close: () => void s.closed++,
      } as AnnouncementStream,
    };
    return s;
  };
  const w = world();
  const s = stream();
  const f = w.feed();
  collect(s.stream, f);
  s.push({ kind: "present", prefix: P("alice", 1) });
  s.push({ kind: "available", prefix: P("alice", 2) });
  s.push({ kind: "unavailable", prefix: P("alice", 1) });
  s.push({ kind: "something else", prefix: P("alice", 2) });
  await settle();
  assert.equal(f.synced, false);
  s.sync();
  await settle();
  assert.equal(f.synced, true);
  assert.deepEqual(f.paths("alice"), [], "any kind that is not present or available is a withdrawal");
  s.push({ kind: "available", prefix: P("alice", 3) });
  await settle();
  assert.deepEqual(f.paths("alice"), [P("alice", 3)]);
  s.push(undefined);
  await settle();
  assert.deepEqual(w.ends, ["ended"]);
  const t = stream();
  const g = w.feed();
  collect(t.stream, g);
  t.push(new Error("stream reset"));
  await settle();
  assert.deepEqual(w.ends, ["ended", "failed"]);
  g.close();
  assert.equal(t.closed, 1);
  assert.equal(s.closed, 0);
  f.close();
  assert.equal(s.closed, 1);
});

test("T17 the fence: after the loss step nothing of the old feed reaches a reader, not a delayed set, a derivation, the timed rebuild, the timed re-offer or a late factory result; and not after the replacement either", async () => {
  let release: (() => void) | undefined;
  const w = world({ derive: (label) => (label === "late" ? new Promise<string>((res) => (release = () => res(opaqueOf(label)))) : Promise.resolve(opaqueOf(label))) });
  w.mode.set("bob", "fail");
  w.mode.set("carol", "hold");
  w.answers.set("alice", ["incomplete"]);
  const a = await synced(w, P("alice", 1), P("bob", 1), P("carol", 1));
  w.readers.install(a);
  a.offer(P("late", 1), true); // its derivation is out when the loss comes
  await settle();
  assert.deepEqual(w.take(), ["reconcile alice#1 [1] incomplete"]);
  assert.equal(w.c.pending > 0, true, "a re-offer for alice, a rebuild for bob and carol's limit are pending");
  // The loss step, as its owner runs it: the feed is closed, then the readers are cut.
  a.close();
  w.readers.cut();
  assert.deepEqual(w.take(), ["offline alice#1"]);
  assert.equal(w.readers.current, undefined);
  assert.equal(w.c.pending, 1, "the re-offer and the rebuild are cancelled; what is left is the limit of carol's factory, which is the session's");
  const check = async (when: string) => {
    a.offer(P("alice", 2), true); // a delayed event of the old feed
    release?.(); // the old feed's derivation answers
    w.c.advance(w.limits.retryMs + w.limits.factoryMs);
    await settle();
    assert.deepEqual(w.log.filter((x) => x.startsWith("reconcile") && !x.includes("[9]")), [], `${when}: no reader was reconciled from the old feed`);
    assert.equal(w.built("bob"), when === "after the loss" ? 1 : 2, `${when}: the rebuild the old feed owed was not made`);
  };
  // carol's factory, started under the old feed, answers while nothing is current: kept, not fed.
  w.builds.find((b) => b.label === "carol")!.ok();
  await settle();
  assert.deepEqual(w.take(), []);
  await check("after the loss");
  assert.equal(w.c.pending, 0, "and no timer of the old feed is left");
  // The replacement. Every reader is reconciled from ITS set; bob is built again at once.
  w.mode.set("bob", "ok");
  const b = await synced(w, P("alice", 9), P("bob", 9), P("carol", 9));
  w.readers.install(b);
  await settle();
  assert.deepEqual(w.take().sort(), ["reconcile alice#1 [9] complete", "reconcile bob#3 [9] complete", "reconcile carol#2 [9] complete"]);
  await check("after the replacement");
  assert.deepEqual(w.take(), []);
});

test("T17 install over a current feed (the handoff): the old feed is fenced, every reader is taken offline once and then reconciled from the new feed's set, in that order; installing the same feed again does nothing", async () => {
  const w = world();
  const a = await synced(w, P("alice", 1), P("bob", 1));
  w.readers.install(a);
  await settle();
  w.take();
  const b = await synced(w, P("alice", 2));
  assert.equal(w.readers.install(b), true);
  const got = w.take();
  assert.deepEqual(got.slice(0, 2).sort(), ["offline alice#1", "offline bob#2"], "all cut first");
  assert.deepEqual(got.slice(2).sort(), ["reconcile alice#1 [2] complete", "reconcile bob#2 [] complete"]);
  a.offer(P("alice", 3), true);
  assert.deepEqual(w.take(), [], "the old feed is fenced");
  assert.equal(w.readers.install(b), true);
  assert.deepEqual(w.take(), []);
  assert.equal(w.readers.current, b);
});

test("T17 calls made from inside a reader are run after the step under way: a loss asked for from inside an install's reconcile cuts every reader, after all of them were reconciled", async () => {
  const w = world();
  const a = await synced(w, P("alice", 1), P("bob", 1));
  w.readers.install(a);
  await settle();
  w.readers.cut();
  w.take();
  const b = await synced(w, P("alice", 2), P("bob", 2));
  // alice's reader, as its reconcile runs, has the owner run the loss step (a report callback).
  let asked = false;
  const real = w.log.push.bind(w.log);
  w.log.push = (...items: string[]) => {
    const n = real(...items);
    if (!asked && items[0]!.startsWith("reconcile alice")) {
      asked = true;
      b.close();
      w.readers.cut();
      real("-- cut() returned");
    }
    return n;
  };
  w.readers.install(b);
  const got = w.take();
  assert.equal(got[0], "reconcile alice#1 [2] complete");
  assert.equal(got[1], "-- cut() returned", "the cut asked for inside is not run inside");
  assert.deepEqual(got.slice(2).sort(), ["offline alice#1", "offline bob#2"], "bob is not reconciled from a feed that was closed meanwhile, and both are cut");
  assert.equal(w.readers.current, undefined);
});

test("T17 a reader that throws from offline() does not keep the others online, and cut() twice is once", async () => {
  const w = world();
  const a = await synced(w, P("alice", 1), P("bob", 1));
  w.readers.install(a);
  await settle();
  w.take();
  const real = w.log.push.bind(w.log);
  w.log.push = (...items: string[]) => {
    const n = real(...items);
    if (items[0]!.startsWith("offline alice")) throw new Error("offline failed");
    return n;
  };
  w.readers.cut();
  w.readers.cut();
  assert.deepEqual(w.take().sort(), ["offline alice#1", "offline bob#2"]);
});

test("T17 close(): every reader is released, a factory under way is aborted and its late result released, no timer is left, and nothing is installed afterwards", async () => {
  const w = world();
  w.mode.set("carol", "hold");
  w.mode.set("dave", "fail");
  w.answers.set("alice", ["incomplete"]);
  const a = await synced(w, P("alice", 1), P("carol", 1), P("dave", 1));
  w.readers.install(a);
  await settle();
  w.take();
  assert.equal(w.c.pending > 0, true);
  w.readers.close();
  assert.deepEqual(w.take(), ["release alice#1"]);
  assert.equal(w.c.pending, 0);
  const carol = w.builds.find((b) => b.label === "carol")!;
  assert.equal(carol.signal.aborted, true);
  carol.ok();
  await settle();
  assert.deepEqual(w.take(), ["release carol#2"]);
  assert.equal(w.readers.install(await synced(w, P("alice", 2))), false);
  assert.deepEqual(w.readers.view(), []);
  w.readers.close();
});

test("T17 bounds: a session keeps at most 256 readers; a label beyond that gets none and is counted", async () => {
  const w = world({ limits: { labels: 2 } });
  const a = await synced(w, P("a", 1), P("b", 1));
  w.readers.install(a);
  await settle();
  // The feed's own bound is the same number, so a third label needs a second feed to arrive.
  w.readers.cut();
  const b = await synced(w, P("c", 1), P("a", 2));
  w.readers.install(b);
  await settle();
  assert.deepEqual(w.builds.map((x) => x.label), ["a", "b"]);
  assert.equal(w.readers.dropped, 1);
});
