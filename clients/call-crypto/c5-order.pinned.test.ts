// C5 ordering/epoch tamper rows on the PRODUCT DecryptBridge with real pinned crypto (moq 4a6f522).
// Each row is something the existing suites do not exercise (credited elsewhere, not repeated here:
// B04 different-secret forged epochs, B05/B09 same-generation resubscription duplicates, P*/B10/G3
// frame index, T1/T2 kid, T3/T4 high unauthenticated groups, K1-K4 exhaustion).
//   E1/E2 same-secret EPOCH tamper: a relay serves one real epoch's ciphertext under another real
//         epoch's names (manifest: probe refused; media: accepted instance, track refused), with a
//         positive control on the identical wiring.
//   O1    replay of REAL older media ciphertext after the mark advanced past the 120 ms window. The
//         replayed frames are byte-for-byte unchanged, timestamps included (not current timestamps).
//   O0    pin property of a CHECKED SOURCE: a conforming publisher's own track refuses an older start
//         with a newer timestamp (moq-net Track admission, TimestampMismatch 57). It says nothing about
//         a relay: frame timestamps are not AEAD-authenticated at this pin (AES-GCM with no additional
//         data; the nonce binds group start and frame index only), so a relay CAN retimestamp (O6, O7).
//   O2    the 120 ms media window on the adapter from AUTHENTICATED older starts, at two timescales,
//         under explicit track metadata maxAge: 0 (freshness control: the live mirror reader gets only
//         the newest group), null and 30 s (the same live reader receives the in-window late groups).
//   O6    malicious relay: an older media start held back and released after the newest, ciphertext,
//         start and index preserved, frame timestamps rewritten to "current" ms(30000+index).
//   O7    the same retimestamping on an older MANIFEST snapshot.
//   O3    zero reorder for catalog.json: an older start by one tick is refused where media would deliver.
//   O4    replay of a REAL older manifest snapshot: never applied, track list never rolled back.
//   O5    a DUPLICATE group (same start, same ciphertext) delivered twice in ONE subscription: refused
//         at the mirror (`mirror_group`, the plaintext mirror will not reuse a start) before the gate.
// Refusal rows assert no plaintext reaches the mirror and the mark does not move; each row asserts
// its own charge (authentication spends crypto open budget, E1 charges retries, O1/O5/O6 assert 0).
// Review d19a4cd4 corrected an earlier universal claim that live subscriptions only move forward: a
// late group is suppressed by track freshness (maxAge 0, the moq-net default these fixtures inherit
// unless they set it), not by the subscription. Fixtures that depend on it now state maxAge.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Path, Time } from "@moq/net";
import { Duration } from "@moq/clock";
import { followConnector, type BridgeEvent } from "./bridge.ts";
import { MARK, dec, enc, follow, js, ms, readFrames, sleep, until, world } from "./pinned-support.ts";

const bound = (t: any, k: PropertyKey) => {
  const v = Reflect.get(t, k, t);
  return typeof v === "function" ? v.bind(t) : v;
};
const markOf = (w: any, name: string) => w.dec.policy.inspect().tracks.find((t: any) => t.name === name);
const refused = (events: BridgeEvent[], track: string, result?: string) =>
  events.filter((e) => e.kind === "frame_refused" && e.track === track && (result === undefined || (e as any).result === result)) as any[];

/**
 * A relay model over one physical track, on real ciphertext only (no byte is changed):
 *  - records every raw frame as forwarded, per group start;
 *  - `armed.start`: present the NEXT raw group as that recorded group (its start and recorded frames,
 *    byte for byte; the real group is dropped): a replay;
 *  - `hold(starts)` / `holdNext(n)` / `release()`: keep those real groups (or the next n) back and
 *    deliver them after later groups, as racing QUIC group streams can. An honest in-process relay
 *    does not reorder: its publisher writes in order, and under maxAge 0 a superseded group is not
 *    kept fresh for a live subscriber;
 *  - `retime.set(start, index => timestamp)`: rewrite the frame timestamps of that group as the
 *    reader sees them (ciphertext, start and index unchanged). `seen` keeps the raw frames.
 */
function relayModel(physical: () => string) {
  const seen = new Map<bigint, any[]>();
  const armed: { start?: bigint } = {};
  const holding = new Set<bigint>();
  const retime = new Map<bigint, (index: number) => any>();
  let holdNext = 0;
  const held: any[] = [];
  let released = false;
  let wake: () => void = () => {};
  const record = (g: any) => {
    const start: bigint = g.start;
    if (!seen.has(start)) seen.set(start, []);
    return new Proxy(g, {
      get(gt, gk) {
        if (gk !== "readFrameIndex") return bound(gt, gk);
        return async (...a: any[]) => {
          const f = await gt.readFrameIndex(...a);
          if (f) seen.get(start)!.push(f);
          const rt = retime.get(start);
          return f && rt ? { ...f, timestamp: rt(f.index) } : f;
        };
      },
    });
  };
  const edit = (remote: any) =>
    new Proxy(remote, {
      get(t, k) {
        if (k !== "track") return bound(t, k);
        return (n: string) => {
          const tr = t.track(n);
          if (n !== physical()) return tr;
          return new Proxy(tr, {
            get(tt, kk) {
              if (kk !== "subscribe") return bound(tt, kk);
              return (x: any) => {
                const st = tt.subscribe(x);
                let pending: Promise<any> | undefined;
                return new Proxy(st, {
                  get(_, sk) {
                    if (sk !== "recvGroup") return bound(st, sk);
                    return async () => {
                      for (;;) {
                        if (released && held.length) return record(held.shift());
                        const next: Promise<any> = (pending ??= st.recvGroup());
                        const woke = new Promise<null>((r) => (wake = () => r(null)));
                        const r = await Promise.race([next.then((g: any) => ({ g })), woke]);
                        if (r === null) continue;
                        pending = undefined;
                        const g = r.g;
                        if (!g) return g;
                        if (holdNext > 0) {
                          holdNext--;
                          holding.add(g.start);
                        }
                        if (holding.has(g.start)) {
                          held.push(g);
                          continue;
                        }
                        const replay = armed.start;
                        if (replay === undefined) return record(g);
                        armed.start = undefined;
                        const frames = [...(seen.get(replay) ?? [])];
                        assert.ok(frames.length > 0, `nothing recorded for ${replay}`);
                        return new Proxy(g, {
                          get(gt, gk) {
                            if (gk === "start") return replay;
                            if (gk === "readFrameIndex") return async () => frames.shift();
                            return bound(gt, gk);
                          },
                        });
                      }
                    };
                  },
                });
              };
            },
          });
        };
      },
    });
  return {
    edit,
    seen,
    armed,
    held,
    retime,
    hold: (starts: bigint[]) => starts.forEach((x) => holding.add(x)),
    holdNext: (n: number) => (holdNext += n),
    release: () => {
      released = true;
      wake();
    },
  };
}

/** Mirror groups (start -> plaintext frames) observed on `sub` until `stop` holds or `limit` ms. */
async function drainMirror(sub: any, stop: (g: Map<bigint, string[]>) => boolean, limit = 2500) {
  const groups = new Map<bigint, string[]>();
  const end = Date.now() + limit;
  while (Date.now() < end && !stop(groups)) {
    const g = await Promise.race([sub.recvGroup(), sleep(Math.max(1, end - Date.now())).then(() => undefined)]);
    if (!g) break;
    const frames: string[] = [];
    groups.set(g.start, frames);
    for (;;) {
      const f = await Promise.race([g.readFrame(), sleep(300).then(() => "late" as const)]);
      if (!f || f === "late") break;
      frames.push(dec.decode(f.payload));
    }
  }
  return groups;
}

/** Write one group whose frames carry timestamp `tsMs` (independent of the group start). */
function writeAt(w: any, name: string, start: bigint, frames: number, tsMs: number) {
  const g = w.local[name].createGroup(start);
  for (let i = 0; i < frames; i++) g.writeFrame({ payload: enc.encode(`${MARK}:${name}:${start}:${i}:ts${tsMs}`), timestamp: ms(tsMs + i) });
  return g;
}

// ---------------------------------------------------------------- epoch tamper (same secret)

for (const tamper of [false, true] as const)
  test(`E1 ${tamper ? "same-secret EPOCH tamper" : "POSITIVE CONTROL"}: media of one real epoch served under another real epoch's name`, { timeout: 20_000 }, async () => {
    const w = await world({ tracks: { video: 1000 } });
    // Two real publications with the SAME credential (e.g. a second device): epochs e1 < e2.
    const p1 = await w.startPublisher();
    const p2 = await w.startPublisher();
    const [older, newer] = p1.epoch < p2.epoch ? [p1, p2] : [p2, p1];
    const wanted = String(await newer.generation.name("video"));
    const served = String(await older.generation.name("video"));
    assert.notEqual(wanted, served, "physical names are epoch-bound");
    const olderRemote = await followConnector(w.relay, w.abs)(older.epoch, new AbortController().signal);
    assert.ok(olderRemote);
    w.setEdit((remote: any, epoch: string) =>
      !tamper || epoch !== newer.epoch
        ? remote
        : new Proxy(remote, {
            get(t, k) {
              if (k !== "track") return bound(t, k);
              return (n: string) => {
                if (n !== wanted) return t.track(n);
                const tr = olderRemote!.track(served);
                return new Proxy(tr, {
                  get(tt, kk) {
                    if (kk !== "subscribe") return bound(tt, kk);
                    return (x: any) => new Proxy(tt.subscribe(x), { get: (st, sk) => (sk === "name" ? wanted : bound(st, sk)) });
                  },
                });
              };
            },
          }),
    );
    try {
      w.dec.announce(w.rel(newer.epoch));
      await until(() => w.events.some((e) => e.kind === "accepted" && (e as any).epoch === newer.epoch), "newer accepted (its manifest is genuine)");
      await until(() => w.dec.trackWindow("video") !== undefined, "video admitted");
      const sub = await w.mirrored("video");
      // Both publishers encrypt the same local plaintext, each under its own epoch.
      w.write("video", 10_000, 2).finish();
      if (!tamper) {
        const got = await readFrames(sub, 2);
        assert.ok(got.every((x) => x.includes(":video:10000:")), "control: plaintext delivered");
        return;
      }
      await until(() => w.events.some((e) => e.kind === "track_failed" && e.track === "video"), "epoch tamper detected");
      assert.equal((w.events.find((e) => e.kind === "track_failed") as any).error, "Failure:authentication");
      const mirror = await drainMirror(sub, () => false, 600);
      assert.equal([...mirror.values()].flat().length, 0, `no plaintext from the other epoch: ${js([...mirror])}`);
      assert.equal(markOf(w, "video").mark, undefined, "no mark from a foreign epoch");
      // Every resubscription is served the foreign epoch again: each is an authentication failure,
      // charged to C1's resubscription budget (B08), never a delivery.
      const fails = w.events.filter((e) => e.kind === "track_failed" && e.track === "video") as any[];
      assert.ok(fails.every((e) => e.error === "Failure:authentication"), js(fails));
      const resubs = markOf(w, "video").resubs;
      assert.ok(resubs >= 1 && resubs <= 6, `charged within the C1 budget: ${resubs}`);
    } finally {
      await w.dec.close();
      await p1.b.retire();
      await p2.b.retire();
    }
  });

test("E2 same-secret EPOCH tamper on the MANIFEST: the newer epoch's probe fails on the older epoch's snapshot and is barred", { timeout: 20_000 }, async () => {
  const w = await world({ tracks: { video: 1000 } });
  const p1 = await w.startPublisher();
  const p2 = await w.startPublisher();
  const [older, newer] = p1.epoch < p2.epoch ? [p1, p2] : [p2, p1];
  const wanted = String(await newer.generation.name("bridge.tracks"));
  const served = String(await older.generation.name("bridge.tracks"));
  const olderRemote = await followConnector(w.relay, w.abs)(older.epoch, new AbortController().signal);
  w.setEdit((remote: any, epoch: string) =>
    epoch !== newer.epoch
      ? remote
      : new Proxy(remote, {
          get(t, k) {
            if (k !== "track") return bound(t, k);
            return (n: string) => {
              if (n !== wanted) return t.track(n);
              const tr = olderRemote!.track(served);
              return new Proxy(tr, {
                get(tt, kk) {
                  if (kk !== "subscribe") return bound(tt, kk);
                  return (x: any) => new Proxy(tt.subscribe(x), { get: (st, sk) => (sk === "name" ? wanted : bound(st, sk)) });
                },
              });
            };
          },
        }),
  );
  try {
    w.dec.announce(w.rel(newer.epoch));
    await until(() => w.events.some((e) => e.kind === "probe_failed" && (e as any).epoch === newer.epoch), "probe fails on the foreign-epoch snapshot");
    assert.ok(w.dec.policy.inspect().bars.some((x: any) => x.epoch === newer.epoch), "barred (authentication), not timed out");
    assert.ok(!w.events.some((e) => e.kind === "accepted" || e.kind === "manifest_applied"), js(w.events));
    assert.equal(w.dec.applied(newer.epoch), undefined);
    assert.equal(await follow(w.subLocal, w.mirrorPath, 200), undefined, "no mirror");
  } finally {
    await w.dec.close();
    await p1.b.retire();
    await p2.b.retire();
  }
});

// ---------------------------------------------------------------- media order

test("O0 pin property: an older group start carrying a NEWER timestamp is refused at the source track (TimestampMismatch 57)", async () => {
  const w = await world({ tracks: { video: 1000 } });
  writeAt(w, "video", 20_000n, 1, 20_000).finish();
  const g = w.local.video.createGroup(19_000n);
  assert.throws(() => g.writeFrame({ payload: enc.encode("x"), timestamp: ms(20_050) }), (e: any) => e?.code === 57);
  // The same older start with an older timestamp is an ordinary late group.
  const ok = w.local.video.createGroup(18_000n);
  ok.writeFrame({ payload: enc.encode("y"), timestamp: ms(18_000) });
  ok.finish();
  await w.dec.close();
});

test("O1 replay of REAL older media ciphertext beyond the 120 ms window: too_old, no plaintext, mark kept, not charged; later groups deliver", { timeout: 20_000 }, async () => {
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch, generation } = await w.startPublisher();
  const physical = String(await generation.name("video"));
  const r = relayModel(() => physical);
  w.setEdit(r.edit);
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.trackWindow("video") !== undefined, "admitted");
    assert.equal(w.dec.trackWindow("video"), 120n, "I8: 120 ms at timescale 1000");
    const sub = await w.mirrored("video");
    // One group at a time: under the fixture's default maxAge 0 a superseded group is not kept fresh
    // for a live subscriber (see relayModel), so each group is read before the next is written.
    w.write("video", 10_000, 2).finish();
    await readFrames(sub, 2);
    w.write("video", 20_000, 1).finish();
    await readFrames(sub, 1);
    assert.deepEqual(markOf(w, "video").mark, { group: 20_000n, index: 0 });
    assert.equal(r.seen.get(10_000n)?.length, 2, "real ciphertext recorded");
    // The relay replays group 10_000's ciphertext (authentic, but 10 s behind the mark).
    r.armed.start = 10_000n;
    w.write("video", 30_000, 1).finish(); // this real group is what the relay swaps out
    await until(() => refused(w.events, "video").length === 2, "both replayed frames refused");
    const layers = new Set(refused(w.events, "video").map((e) => e.result));
    assert.ok([...layers].every((x) => x === "too_old" || x === "mirror_group"), js([...layers]));
    w.write("video", 40_000, 1).finish();
    const mirror = await drainMirror(sub, (g) => g.has(40_000n));
    assert.equal(mirror.get(40_000n)?.length, 1, "a later real group delivers");
    assert.ok(mirror.get(40_000n)![0].startsWith(`${MARK}:video:40000:0:`));
    assert.ok(!mirror.has(10_000n), `the replayed start never reappears in the mirror: ${js([...mirror])}`);
    assert.deepEqual(markOf(w, "video").mark, { group: 40_000n, index: 0 });
    assert.equal(markOf(w, "video").resubs, 0, "a replay is refused, not charged");
    assert.ok(!w.events.some((e) => e.kind === "track_failed"), js(w.events.filter((e) => e.kind !== "manifest_applied")));
  } finally {
    await w.dec.close();
    await b.retire();
  }
});

const MAX_AGE = [
  { label: "maxAge 0 (freshness control)", value: Duration.ZERO, delivers: false },
  { label: "maxAge null", value: null, delivers: true },
  { label: "maxAge 30 s (Hang media default)", value: Duration.millis(30_000), delivers: true },
] as const;

for (const scale of [1000, 90_000] as const)
  for (const age of MAX_AGE)
    test(`O2 media window on reordered AUTHENTIC groups (timescale ${scale}, ${age.label}): mark-window admitted, mark-window-1 too_old; the same live mirror reader receives the in-window late groups iff the track keeps them fresh`, { timeout: 20_000 }, async () => {
      const w = await world({ tracks: { video: scale }, maxAge: { video: age.value } });
      const { b, epoch, generation } = await w.startPublisher();
      const physical = String(await generation.name("video"));
      const r = relayModel(() => physical);
      w.setEdit(r.edit);
      const win = (120n * BigInt(scale)) / 1000n;
      const top = 1_000_000n;
      const [outside, boundary, inside] = [top - win - 1n, top - win, top - 1n];
      try {
        w.dec.announce(w.rel(epoch));
        await until(() => w.dec.trackWindow("video") !== undefined, "admitted");
        assert.equal(w.dec.trackWindow("video"), win, "I8 120 ms in track ticks");
        const sub = await w.mirrored("video");
        // Published in order by an honest publisher; the relay holds the three older groups back.
        r.hold([outside, boundary, inside]);
        writeAt(w, "video", outside, 1, 49_000).finish();
        await until(() => r.held.length === 1, "outside held");
        writeAt(w, "video", boundary, 1, 49_100).finish();
        await until(() => r.held.length === 2, "boundary held");
        writeAt(w, "video", inside, 2, 49_200).finish();
        await until(() => r.held.length === 3, "inside held");
        writeAt(w, "video", top, 1, 50_000).finish();
        await until(() => markOf(w, "video")?.mark?.group === top, "newest group marked first");
        r.release();
        await until(() => refused(w.events, "video").length >= 1 && (markOf(w, "video").remembered ?? 0) >= 3, "reordered groups gated");
        // C1 is identical under every maxAge: freshness is a delivery property, not a gate input.
        const tooOld = refused(w.events, "video", "too_old");
        assert.deepEqual(tooOld.map((e) => e.group), [outside], js(w.events.filter((e) => e.kind === "frame_refused")));
        assert.equal(refused(w.events, "video").length, 1, "only the outside group is refused");
        assert.ok(markOf(w, "video").remembered >= 3, js(markOf(w, "video")));
        assert.deepEqual(markOf(w, "video").mark, { group: top, index: 0 }, "older groups never move the mark");
        const mirror = await drainMirror(sub, (g) => !age.delivers ? false : (g.get(inside)?.length ?? 0) === 2 && (g.get(boundary)?.length ?? 0) === 1 && g.has(top), age.delivers ? 2500 : 1200);
        // The outside group's mirror slot is allocated before the gate, so a reader may see an EMPTY
        // group at that start; it never carries a frame (no payload leak).
        assert.equal(mirror.get(outside)?.length ?? 0, 0, `outside the window: no plaintext ${js([...mirror])}`);
        if (age.delivers) {
          assert.equal(mirror.get(boundary)?.length, 1, `boundary delivered to the live reader: ${js([...mirror])}`);
          assert.equal(mirror.get(inside)?.length, 2, `inside delivered to the live reader: ${js([...mirror])}`);
          assert.ok(mirror.get(inside)!.every((x) => x.startsWith(`${MARK}:video:${inside}:`)));
          assert.equal(mirror.get(top)?.length, 1);
        } else {
          // Freshness control: the track metadata (maxAge 0) keeps only the newest group fresh, so the
          // admitted in-window frames are mirrored but not delivered to this live reader.
          assert.deepEqual([...mirror.keys()].filter((k) => (mirror.get(k)?.length ?? 0) > 0), [top], `maxAge 0: only the newest is delivered ${js([...mirror])}`);
        }
      } finally {
        await w.dec.close();
        await b.retire();
      }
    });

test("O3 zero reorder for catalog.json on reordered AUTHENTIC groups: one tick below the mark is too_old (the same reorder on media is admitted)", { timeout: 20_000 }, async () => {
  const w = await world({ tracks: { video: 1000, "catalog.json": 1000 } });
  const { b, epoch, generation } = await w.startPublisher();
  const rc = relayModel(() => physCat);
  const rv = relayModel(() => physVid);
  const physCat = String(await generation.name("catalog.json"));
  const physVid = String(await generation.name("video"));
  w.setEdit((remote: any) => rv.edit(rc.edit(remote)));
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.trackWindow("catalog.json") !== undefined && w.dec.trackWindow("video") !== undefined, "admitted");
    assert.equal(w.dec.trackWindow("catalog.json"), 0n);
    assert.equal(w.dec.trackWindow("video"), 120n);
    for (const [name, r] of [["catalog.json", rc], ["video", rv]] as const) {
      r.hold([19_999n]);
      writeAt(w, name, 19_999n, 1, 19_999).finish();
      await until(() => r.held.length === 1, `${name} older group held`);
      writeAt(w, name, 20_000n, 1, 20_000).finish();
      await until(() => markOf(w, name)?.mark?.group === 20_000n, `${name} newest marked`);
      r.release();
    }
    await until(() => refused(w.events, "catalog.json", "too_old").length === 1, "catalog older start refused");
    await until(() => markOf(w, "video").remembered >= 2, "media older start admitted");
    assert.equal(refused(w.events, "video").length, 0, "control: the same one-tick reorder on media is admitted");
    assert.deepEqual(markOf(w, "catalog.json").mark, { group: 20_000n, index: 0 });
    assert.equal(markOf(w, "catalog.json").remembered, 1, "nothing remembered below a window-0 mark");
  } finally {
    await w.dec.close();
    await b.retire();
  }
});

// ---------------------------------------------------------------- manifest order

test("O4 replay of a REAL older manifest snapshot: refused (window 0), never applied, track list never rolled back", { timeout: 20_000 }, async () => {
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch, generation } = await w.startPublisher(undefined, 60_000); // refresh only on change
  const physical = String(await generation.name("bridge.tracks"));
  const r = relayModel(() => physical);
  w.setEdit(r.edit);
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.events.some((e) => e.kind === "manifest_applied"), "first snapshot");
    const first = w.dec.applied(epoch)!;
    assert.ok(r.seen.get(first)?.length, "first snapshot ciphertext recorded");
    // A new track changes the listing: a newer snapshot names it.
    w.local.audio = w.plain.broadcast.createTrack("audio", { timescale: 1000 as Time.Timescale });
    await until(() => w.events.some((e) => e.kind === "manifest_applied" && e.names.includes("audio")), "newer snapshot with audio");
    const newer = w.dec.applied(epoch)!;
    assert.ok(newer > first);
    const appliedBefore = w.events.filter((e) => e.kind === "manifest_applied").length;
    // The relay swaps the next manifest group for the recorded first snapshot (authentic, older).
    r.armed.start = first;
    w.local.data = w.plain.broadcast.createTrack("data", { timescale: null }); // forces a next group
    await until(() => refused(w.events, "bridge.tracks", "too_old").length === 1, "older snapshot refused");
    assert.equal(w.dec.applied(epoch), newer, "the applied snapshot never goes back");
    assert.equal(w.events.filter((e) => e.kind === "manifest_applied").length, appliedBefore, "nothing applied from the replay");
    assert.ok(!w.events.some((e) => e.kind === "manifest_applied" && e.group === first && w.events.indexOf(e) >= appliedBefore));
    assert.ok(w.dec.trackWindow("audio") !== undefined, "audio stays admitted (no rollback to the older listing)");
    assert.ok(!w.events.some((e) => e.kind === "track_failed" && e.track === "bridge.tracks"), "a replay is not charged");
    // The next genuine change still applies.
    w.local.extra = w.plain.broadcast.createTrack("extra", { timescale: 1000 as Time.Timescale });
    await until(() => w.events.some((e) => e.kind === "manifest_applied" && e.names.includes("extra")), "later snapshot applies");
  } finally {
    await w.dec.close();
    await b.retire();
  }
});

// ---------------------------------------------------------------- relay retimestamping

test("O6 malicious relay RETIMESTAMPS a held older media group to current ms(30000+index): authenticates (timestamp not in the AEAD), then too_old; no plaintext, mark kept, not charged; later genuine frame delivers", { timeout: 20_000 }, async () => {
  // maxAge null, explicit: freshness cannot hide a delivery, so only C1 stands between the group and the reader.
  const w = await world({ tracks: { video: 1000 }, maxAge: { video: null } });
  const { b, epoch, generation } = await w.startPublisher();
  const physical = String(await generation.name("video"));
  const r = relayModel(() => physical);
  w.setEdit(r.edit);
  const top = 30_000n;
  const older = top - 121n; // one tick outside the 120 ms window; never created in the mirror before the gate sees it
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.trackWindow("video") !== undefined, "admitted");
    const sub = await w.mirrored("video");
    r.hold([older]);
    r.retime.set(older, (index) => ms(30_000 + index)); // at or after the newest group's own timestamp
    writeAt(w, "video", older, 2, Number(older)).finish();
    await until(() => r.held.length === 1, "older held");
    writeAt(w, "video", top, 1, Number(top)).finish();
    await until(() => markOf(w, "video")?.mark?.group === top, "newest marked");
    r.release();
    await until(() => refused(w.events, "video").length === 2, "both retimestamped frames refused");
    // Decryption succeeded on altered timestamps (no authentication failure), and C1 refused by start.
    assert.deepEqual(refused(w.events, "video").map((e) => `${e.group}:${e.index}:${e.result}`), [`${older}:0:too_old`, `${older}:1:too_old`]);
    assert.ok(!w.events.some((e) => e.kind === "track_failed"), "no authentication failure: the timestamp is not authenticated");
    assert.equal(markOf(w, "video").resubs, 0, "nothing charged");
    assert.deepEqual(markOf(w, "video").mark, { group: top, index: 0 }, "mark unchanged");
    writeAt(w, "video", top + 50n, 1, Number(top) + 50).finish();
    const mirror = await drainMirror(sub, (g) => g.has(top + 50n) && (g.get(top + 50n)?.length ?? 0) === 1);
    assert.equal(mirror.get(older)?.length ?? 0, 0, `no plaintext from the retimestamped group: ${js([...mirror])}`);
    assert.equal(mirror.get(top + 50n)?.length, 1, "later genuine frame delivers");
    assert.deepEqual(markOf(w, "video").mark, { group: top + 50n, index: 0 });
  } finally {
    await w.dec.close();
    await b.retire();
  }
});

test("O7 malicious relay RETIMESTAMPS a held older MANIFEST snapshot to CURRENT wall-clock ms (at or after the newer applied snapshot's own timestamp): too_old (window 0), the newer track list is never rolled back, not charged; a later genuine snapshot applies", { timeout: 20_000 }, async () => {
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch, generation } = await w.startPublisher(undefined, 60_000); // a snapshot only on change
  const physical = String(await generation.name("bridge.tracks"));
  const r = relayModel(() => physical);
  w.setEdit(r.edit);
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.events.some((e) => e.kind === "manifest_applied"), "first snapshot");
    // Hold the next snapshot (adds audio); the one after it (adds data) arrives first.
    r.holdNext(1);
    w.local.audio = w.plain.broadcast.createTrack("audio", { timescale: 1000 as Time.Timescale });
    await until(() => r.held.length === 1, "audio snapshot held");
    const heldStart: bigint = r.held[0].start;
    w.local.data = w.plain.broadcast.createTrack("data", { timescale: null });
    await until(() => w.events.some((e) => e.kind === "manifest_applied" && e.names.includes("data")), "newer snapshot (audio + data) applied first");
    const newer = w.dec.applied(epoch)!;
    assert.ok(newer > heldStart);
    const appliedBefore = w.events.filter((e) => e.kind === "manifest_applied").length;
    // Manifest starts and timestamps are epoch milliseconds (bridge.ts publishes Date.now()), so
    // "current" means now: at or after the newer applied snapshot's own (raw, relay-seen) timestamp.
    const newerTs = Number(r.seen.get(newer)![0].timestamp.asMillis());
    const nowMs = Date.now();
    assert.ok(nowMs >= newerTs, `rewritten timestamp ${nowMs} is at or after the newer snapshot's ${newerTs}`);
    const rewritten: number[] = [];
    r.retime.set(heldStart, (index) => {
      rewritten.push(nowMs + index);
      return ms(nowMs + index);
    });
    r.release();
    await until(() => refused(w.events, "bridge.tracks", "too_old").length === 1, "retimestamped older snapshot refused");
    assert.ok(rewritten.length >= 1 && rewritten.every((t) => t >= newerTs), `the relay presented current timestamps: ${js(rewritten)} vs ${newerTs}`);
    assert.equal(w.dec.applied(epoch), newer, "the applied snapshot never goes back");
    assert.equal(w.events.filter((e) => e.kind === "manifest_applied").length, appliedBefore, "nothing applied from the held snapshot");
    assert.ok(w.dec.trackWindow("data") !== undefined, "data stays admitted (no rollback to the audio-only listing)");
    assert.ok(!w.events.some((e) => e.kind === "track_failed" && e.track === "bridge.tracks"), "not charged");
    w.local.extra = w.plain.broadcast.createTrack("extra", { timescale: 1000 as Time.Timescale });
    await until(() => w.events.some((e) => e.kind === "manifest_applied" && e.names.includes("extra")), "later genuine snapshot applies");
  } finally {
    await w.dec.close();
    await b.retire();
  }
});

// ---------------------------------------------------------------- duplicates

test("O5 DUPLICATE group (same start, same ciphertext) twice in one subscription: refused at the mirror, plaintext once, not charged", { timeout: 20_000 }, async () => {
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch, generation } = await w.startPublisher();
  const physical = String(await generation.name("video"));
  const r = relayModel(() => physical);
  w.setEdit(r.edit);
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.trackWindow("video") !== undefined, "admitted");
    const sub = await w.mirrored("video");
    w.write("video", 10_000, 3).finish();
    const first = await drainMirror(sub, (g) => (g.get(10_000n)?.length ?? 0) === 3);
    assert.equal(first.get(10_000n)?.length, 3);
    r.armed.start = 10_000n; // the relay delivers group 10_000 again, byte for byte
    w.write("video", 10_050, 1).finish();
    await until(() => refused(w.events, "video", "mirror_group").length === 3, "all three duplicates refused at the mirror");
    assert.equal(refused(w.events, "video", "duplicate").length, 0, "refused before the gate (never marked)");
    w.write("video", 10_100, 1).finish();
    const later = await drainMirror(sub, (g) => g.has(10_100n));
    assert.equal(later.get(10_100n)?.length, 1, "later group delivers");
    assert.ok(!later.has(10_000n), `no second copy of the group: ${js([...later])}`);
    assert.deepEqual(markOf(w, "video").mark, { group: 10_100n, index: 0 });
    assert.equal(markOf(w, "video").resubs, 0);
    assert.ok(!w.events.some((e) => e.kind === "track_failed"));
  } finally {
    await w.dec.close();
    await b.retire();
  }
});
