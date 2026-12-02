// C5 narrow tamper rows on the PRODUCT bridges with real pinned crypto (moq 4a6f522):
//   T1/T2 wrong key id (kid) against a real publication: natural refusal and relay-aliased ciphertext
//         (with a correct-kid positive control on the identical wiring);
//   T3/T4 bridge-level HIGH unauthenticated group on a media track and on the manifest.
// Each asserts no plaintext, mirror write, mark, snapshot or budget bypass, and key-accounting reuse.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Origin, Path } from "@moq/net";
import { Credential } from "@moq/e2ee";
import { DecryptBridge, followConnector, type BridgeEvent } from "./bridge.ts";
import { InstancePolicy } from "./reader-policy.ts";
import { enc, follow, readFrames, sleep, until, world } from "./pinned-support.ts";

const LABEL = "alice";
// Far above any real start (manifest starts are wall-clock ms, ~1.8e12), still a safe integer.
const HIGH = 2n ** 52n;
const bound = (t: any, k: PropertyKey) => {
  const v = Reflect.get(t, k, t);
  return typeof v === "function" ? v.bind(t) : v;
};
const credOf = (kid: number) =>
  new Credential({ context: enc.encode(`mjolnir-call/v1/fixture/room/${LABEL}`), kid, secret: new Uint8Array(32).fill(17) });

/**
 * An adversarial relay view: the reader's own physical names are served with the ciphertext of
 * `map[name]` and presented under the requested name (as a real relay could).
 */
function alias(remote: any, map: Map<string, string>) {
  return new Proxy(remote, {
    get(t, k) {
      if (k !== "track") return bound(t, k);
      return (n: string) => {
        const real = map.get(n);
        if (!real) return t.track(n);
        return new Proxy(t.track(real), {
          get(tt, kk) {
            if (kk !== "subscribe") return bound(tt, kk);
            return (x: any) => new Proxy(tt.subscribe(x), { get: (st, sk) => (sk === "name" ? n : bound(st, sk)) });
          },
        });
      };
    },
  });
}

/** A reader with credential `kid`, pointed through `alias` at the real kid-1 publication. */
async function aliasedReader(w: Awaited<ReturnType<typeof world>>, epoch: string, kid: number) {
  const reader = credOf(kid);
  const real = credOf(1);
  const readerOpaque = String(await reader.path("call"));
  const map = new Map<string, string>();
  for (const s of ["bridge.tracks", "video", "catalog.json"])
    map.set(String(await reader.consume(epoch as any).name(s)), String(await real.consume(epoch as any).name(s)));
  const bindings: unknown[] = [];
  const counting = new Proxy(reader, {
    get(t, k) {
      if (k !== "consume") return bound(t, k);
      return (e: any) => {
        const g = t.consume(e);
        bindings.push(g);
        return g;
      };
    },
  });
  const events: BridgeEvent[] = [];
  const local = new Origin.Producer();
  let now = 0;
  const realConnect = followConnector(w.relay, () => w.abs(epoch)); // the REAL broadcast, whatever the reader asked for
  const dec = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid, label: LABEL, opaque: readerOpaque }),
    credential: counting,
    connect: async (e, signal) => {
      const r = await realConnect(e, signal);
      return r && alias(r, map);
    },
    local,
    localPath: Path.from("mirror/k"),
    now: () => now,
    timers: { set: () => undefined, clear() {} },
    report: (e) => events.push(e),
  });
  const path = `${LABEL}/${readerOpaque}/${epoch}`;
  return { dec, events, local, bindings, path, advance: (ms: number) => (now += ms) };
}

test("T1 wrong kid, natural: the reader refuses the real announcement before any transport (opaque differs by kid)", async () => {
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch } = await w.startPublisher();
  const reader = credOf(2);
  const opaque2 = String(await reader.path("call"));
  assert.notEqual(opaque2, w.opaque, "kid is bound into the opaque path");
  let connects = 0;
  const events: BridgeEvent[] = [];
  const dec = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 2, label: LABEL, opaque: opaque2 }),
    credential: reader,
    connect: async () => (connects++, undefined),
    local: new Origin.Producer(),
    localPath: Path.from("mirror/n"),
    report: (e) => events.push(e),
  });
  assert.equal(dec.announce(w.rel(epoch)), "invalid");
  await sleep(300);
  assert.equal(connects, 0);
  assert.deepEqual(events, []);
  assert.equal(dec.load.generations, 0, "no key material derived for a refused announcement");
  await dec.close();
  await b.retire();
  await w.dec.close();
});

for (const kid of [1, 2] as const)
  test(`T2 ${kid === 1 ? "POSITIVE CONTROL kid 1" : "wrong kid 2"}: relay aliases the real kid-1 ciphertext under the reader's own paths/names`, { timeout: 20_000 }, async () => {
    const w = await world({ tracks: { video: 1000 } });
    const { b, epoch } = await w.startPublisher();
    const r = await aliasedReader(w, epoch, kid);
    try {
      r.dec.announce(r.path);
      if (kid === 1) {
        // Same wiring, correct key: accepted, plaintext reaches the reader's mirror.
        await until(() => r.events.some((e) => e.kind === "manifest_applied"), "control accepted");
        const sub = (await follow(r.local, Path.from("mirror/k")))!.track("video").subscribe({});
        w.write("video", 10_000, 1).finish();
        const got = await readFrames(sub, 1);
        assert.ok(got[0].includes(":video:10000:0:"), "control mirror plaintext");
        return;
      }
      await until(() => r.events.some((e) => e.kind === "probe_failed"), "authentication failure");
      // No acceptance, snapshot, mirror or plaintext.
      w.write("video", 10_000, 1).finish();
      await sleep(300);
      assert.ok(!r.events.some((e) => e.kind === "accepted" || e.kind === "manifest_applied"));
      assert.equal(await follow(r.local, Path.from("mirror/k"), 100), undefined, "no mirror announced");
      assert.equal(r.dec.load.epochs, 0);
      assert.deepEqual(r.dec.policy.inspect().tracks, [], "no C1 track state / marks");
      // The candidate is barred (an authentication failure, not a timeout).
      assert.ok(r.dec.policy.inspect().bars.some((x) => x.epoch === epoch));
      // Key accounting: after the bar lapses the epoch is re-probed under the SAME generation (spent
      // opens are not reset), and fails again.
      r.dec.withdraw(r.path);
      r.advance(61_000);
      const n = r.events.length;
      r.dec.announce(r.path);
      await until(() => r.events.slice(n).some((e) => e.kind === "probe_failed"), "second probe fails");
      assert.equal(r.bindings.length, 1, "one consuming generation for the epoch, never rebound");
    } finally {
      await r.dec.close();
      await b.retire();
      await w.dec.close();
    }
  });

/** One-shot transport tamper: the next raw group of `physical` is presented with start HIGH. */
function highOnce(physical: () => string, armed: { on: boolean }) {
  return (remote: any) =>
    new Proxy(remote, {
      get(t, k) {
        if (k !== "track") return bound(t, k);
        return (n: string) => {
          const tr = t.track(n);
          if (n !== physical()) return tr;
          return new Proxy(tr, {
            get(tt, kk) {
              if (kk !== "subscribe") return bound(tt, kk);
              return (x: any) =>
                new Proxy(tt.subscribe(x), {
                  get(st, sk) {
                    if (sk !== "recvGroup") return bound(st, sk);
                    return async () => {
                      const g = await st.recvGroup();
                      if (!g || !armed.on) return g;
                      armed.on = false;
                      return new Proxy(g, { get: (gt, gk) => (gk === "start" ? HIGH : bound(gt, gk)) });
                    };
                  },
                });
            },
          });
        };
      },
    });
}

test("T3 high unauthenticated MEDIA group: refused (authentication), mark/mirror never reach it, later real groups deliver", { timeout: 20_000 }, async () => {
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch, generation } = await w.startPublisher();
  const physical = String(await generation.name("video"));
  const armed = { on: false };
  w.setEdit(highOnce(() => physical, armed));
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.trackWindow("video") !== undefined, "admitted");
    const sub = await w.mirrored("video");
    w.write("video", 10_000, 1).finish();
    await readFrames(sub, 1);
    const markOf = () => w.dec.policy.inspect().tracks.find((t) => t.name === "video")!;
    assert.deepEqual(markOf().mark, { group: 10_000n, index: 0 });
    // The attacker relabels the next real group as HIGH: its nonce binds the real start, so it fails.
    armed.on = true;
    w.write("video", 20_000, 1).finish();
    await until(() => w.events.some((e) => e.kind === "track_failed" && e.track === "video"), "tamper detected");
    const failed = w.events.find((e) => e.kind === "track_failed")!;
    assert.equal((failed as any).error, "Failure:authentication");
    assert.equal(markOf().resubs, 1, "one charged resubscription (C1 budget applies)");
    assert.notEqual(markOf().mark?.group, HIGH, "unauthenticated high group never advances the mark");
    // A later real group is NOT refused as too old (the mark did not jump), and is mirrored.
    w.write("video", 30_000, 1).finish();
    await until(() => markOf().mark?.group === 30_000n, "later real group marked");
    const seen: bigint[] = [];
    const end = Date.now() + 2000;
    while (Date.now() < end && !seen.includes(30_000n)) {
      const g = await Promise.race([sub.recvGroup(), sleep(500).then(() => undefined)]);
      if (g) seen.push(g.start);
    }
    assert.ok(seen.includes(30_000n) && !seen.includes(HIGH), `mirror groups ${seen}`);
    assert.ok(!w.events.some((e) => e.kind === "frame_refused" && (e as any).result === "too_old"));
  } finally {
    await w.dec.close();
    await b.retire();
  }
});

test("T4 high unauthenticated MANIFEST group: no snapshot applied at HIGH, gate keeps ordering, later snapshots apply", { timeout: 20_000 }, async () => {
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch } = await w.startPublisher();
  const physical = String(await credOf(1).consume(epoch as any).name("bridge.tracks"));
  const armed = { on: false };
  w.setEdit(highOnce(() => physical, armed));
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.applied(epoch) !== undefined, "first snapshot");
    armed.on = true; // the next manifest refresh group is presented as HIGH
    await until(() => w.events.some((e) => e.kind === "track_failed" && e.track === "bridge.tracks"), "manifest tamper detected");
    assert.notEqual(w.dec.applied(epoch), HIGH);
    assert.ok(!w.events.some((e) => e.kind === "manifest_applied" && (e as any).group === HIGH));
    // Later real snapshots still apply (the gate did not jump to HIGH).
    const before = w.dec.applied(epoch)!;
    await until(() => (w.dec.applied(epoch) ?? 0n) > before, "later snapshot applied");
    assert.ok(w.dec.applied(epoch)! < HIGH);
    const js = (v: unknown) => JSON.stringify(v, (_, x) => (typeof x === "bigint" ? String(x) : x));
    assert.ok(w.events.some((e) => e.kind === "accepted") && !w.events.some((e) => e.kind === "instance_ended"), js(w.events.filter((e) => e.kind !== "manifest_applied" && e.kind !== "frame_refused")));
  } finally {
    await w.dec.close();
    await b.retire();
  }
});
