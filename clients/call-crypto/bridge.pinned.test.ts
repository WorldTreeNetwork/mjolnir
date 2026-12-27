// C2 bridge integration on the actual pinned adapter: real @moq/e2ee/@moq/net (moq 4a6f522),
// in-process origins standing in for local pages and the relay. No network, browser or codec.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Path, Time } from "@moq/net";
import { Broadcast, Epoch } from "@moq/e2ee";
import { cred, dec, editTrack, enc, follow, js, manualClock, MARK, ms, readFrames, sleep, SUB, until, world } from "./pinned-support.ts";

test("B01 end-to-end: manifest discovery, acceptance, plaintext only in the local mirror", async () => {
  const w = await world();
  const { b, epoch } = await w.startPublisher();
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "accepted"), "accepted");
  await until(() => w.events.some((e) => e.kind === "manifest_applied"), "manifest applied");
  const sub = await w.mirrored("video");
  w.write("video", 10_000, 3).finish();
  const got = await readFrames(sub, 3);
  assert.ok(got.every((s, i) => s.startsWith(`${MARK}:video:10000:${i}:`)), got.join());
  // Relay surface: only physical names, no semantic name or manifest name, no plaintext bytes.
  const relayBc = (await follow(w.relay, w.abs(epoch)))!;
  const listing = relayBc.tracks();
  const names: string[] = [];
  for (let ev = await listing.next(); ev && ev.kind !== "synced"; ev = await listing.next()) if (ev.kind === "added") names.push(ev.name);
  assert.ok(names.length >= 3, names.join());
  for (const n of names) assert.ok(!["video", "catalog.json", "bridge.tracks"].includes(n) && !n.includes("video"), n);
  let scanned = 0;
  for (const n of names) {
    const s = relayBc.track(n).subscribe(SUB);
    const g = await Promise.race([s.recvGroup(), sleep(200).then(() => undefined)]);
    if (g)
      for (let f = await g.readFrame(); f; f = await g.readFrame()) {
        scanned++;
        const text = dec.decode(f.payload);
        for (const m of [MARK, "video", "catalog.json", "bridge.tracks", "timescale"]) assert.ok(!text.includes(m), `${m} on relay`);
      }
    s.close();
  }
  assert.ok(scanned >= 4, `scanned ${scanned} relay frames`); // 3 video + >=1 manifest
  // Nothing was routed onto the relay except the publisher's protected broadcast.
  assert.equal(await follow(w.relay, w.mirrorPath, 100), undefined);
  assert.equal(await follow(w.relay, Path.from("local/cam"), 100), undefined);
  b.retire();
  w.dec.close();
});

test("B02 late audio, periodic snapshot refresh, duplicate listing and camera toggle", async () => {
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch } = await w.startPublisher();
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied"), "first manifest");
  const firstApplied = w.dec.applied(epoch)!;
  // Late audio: added after the initial manifest.
  w.local.audio = w.plain.broadcast.createTrack("audio", { timescale: 48000 as Time.Timescale });
  await until(() => w.events.some((e) => e.kind === "manifest_applied" && e.names.includes("audio")), "audio in manifest");
  const audio = await w.mirrored("audio");
  w.write("audio", 20_000, 2).finish();
  assert.equal((await readFrames(audio, 2)).length, 2);
  // Periodic refresh: newer manifest groups keep applying without track changes.
  const before = w.dec.applied(epoch)!;
  await sleep(200);
  assert.ok(w.dec.applied(epoch)! > before && before >= firstApplied);
  // Camera toggle: remove video, list it again; the publisher keeps the protected track.
  const video = await w.mirrored("video");
  w.write("video", 30_000, 1).finish();
  await readFrames(video, 1);
  w.local.video.abort(new Error("camera off"));
  await until(() => w.events.some((e) => e.kind === "manifest_applied" && !e.names.includes("video")), "video removed");
  w.local.video = w.plain.broadcast.createTrack("video", { timescale: 1000 as Time.Timescale });
  await until(() => w.pubEvents.some((e) => e.kind === "listing_duplicate" && e.track === "video"), "duplicate suppressed");
  await until(() => w.events.filter((e) => e.kind === "manifest_applied" && e.names.includes("video")).length > 0, "video relisted");
  w.write("video", 40_000, 2).finish();
  const got = await readFrames(video, 2);
  assert.ok(got.every((s) => s.includes(":video:40000:")), got.join());
  assert.ok(!w.pubEvents.some((e) => e.kind === "group_refused" || e.kind === "listing_refused"), js(w.pubEvents));
  b.retire();
  w.dec.close();
});

test("B03 null-timescale media uses window 0 and keeps null metadata; positive scales convert", async () => {
  const w = await world({ tracks: { video: 90000, data: null, "catalog.json": 1000 } });
  const { b, epoch } = await w.startPublisher();
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied" && e.names.includes("data")), "manifest");
  const data = await w.mirrored("data");
  w.write("data", 5, 3).finish();
  assert.equal((await readFrames(data, 3)).length, 3); // same-group increasing indices deliver
  const tracks = w.dec.policy.inspect().tracks;
  assert.ok(tracks.find((t) => t.name === "data"));
  // In-process relay TRACK_INFO is the publisher's own (null): no difference reported. The lite-06
  // null->1000 encoding needs a real session; covered at the unit level (manifest M13).
  assert.ok(!w.events.some((e) => e.kind === "metadata_difference"), js(w.events));
  b.retire();
  w.dec.close();
});

test("B04 forged greater epochs: absent broadcast times out/ends, wrong key bars, real stream keeps playing", async () => {
  const w = await world();
  const real = await w.startPublisher();
  w.dec.announce(w.rel(real.epoch));
  await until(() => w.events.some((e) => e.kind === "accepted"), "real accepted");
  const video = await w.mirrored("video");
  // Greater epoch announced with no broadcast behind it.
  const ghost = "ffffffff-0000-7000-8000-000000000000";
  w.dec.announce(w.rel(ghost));
  await until(() => w.events.some((e) => (e.kind === "probe_ended" || e.kind === "probe_timeout") && e.epoch === ghost), "ghost probe ended");
  // Greater epoch published under a different secret at the same public path: authentication fails.
  const forged = await w.startPublisher(cred(99));
  // An active relay aliases the forged ciphertext under the physical name the reader requests.
  const wanted = String(await w.c.consume(forged.epoch as any).name("bridge.tracks"));
  const served = String(await forged.generation.name("bridge.tracks"));
  w.setEdit((remote: any, epoch: string) =>
    epoch !== forged.epoch
      ? remote
      : new Proxy(remote, {
          get(t, k) {
            const v = Reflect.get(t, k, t);
            if (k !== "track") return typeof v === "function" ? v.bind(t) : v;
            return (n: string) => {
              if (n !== wanted) return t.track(n);
              const tr = t.track(served);
              return new Proxy(tr, {
                get(tt, kk) {
                  const vv = Reflect.get(tt, kk, tt);
                  if (kk !== "subscribe") return typeof vv === "function" ? vv.bind(tt) : vv;
                  return (x: any) => {
                    const sub = tt.subscribe(x);
                    return new Proxy(sub, { get: (st, sk) => (sk === "name" ? wanted : ((y) => (typeof y === "function" ? y.bind(st) : y))(Reflect.get(st, sk, st))) });
                  };
                },
              });
            };
          },
        }),
  );
  w.dec.announce(w.rel(forged.epoch));
  await until(() => w.events.some((e) => e.kind === "probe_failed" && e.epoch === forged.epoch), "forged probe barred");
  assert.ok(w.dec.policy.inspect().bars.some((x) => x.epoch === forged.epoch));
  assert.ok(!w.events.some((e) => e.kind === "accepted" && e.epoch !== real.epoch));
  w.write("video", 50_000, 2).finish();
  assert.equal((await readFrames(video, 2)).length, 2);
  real.b.retire();
  forged.b.retire();
  w.dec.close();
});

// B05 has no real-time expectation (mjolnir-rurh.9.15). The reader's clock is manual and never
// moves, so no deadline of the reader's (the 1.5 s probe deadline, the quiet and loss rules) can
// run out however slow the machine is; each step waits for the event before it, not for a time.
// What is left of real time is WAIT: how long a step may take before the test gives up on it. It
// is a failure detector and nothing is measured against it. On a machine too slow to make one
// step in ten seconds the test fails with the name of that step.
const WAIT = 10_000;
test("B05 auth failure inside accepted instance: same generation resubscribe keeps marks/mirror", { timeout: 60_000 }, async () => {
  const clock = manualClock();
  const w = await world({ clock });
  const { b, epoch } = await w.startPublisher();
  // Corrupt exactly one transport index on the video track once; later subscriptions are clean.
  let corrupt = 1;
  let videoPhysical = "";
  w.setEdit((remote: any) =>
    new Proxy(remote, {
      get(t, k) {
        const v = Reflect.get(t, k, t);
        if (k !== "track") return typeof v === "function" ? v.bind(t) : v;
        return (name: string) => {
          const tr = t.track(name);
          if (name !== videoPhysical) return tr;
          return new Proxy(tr, {
            get(tt, kk) {
              const vv = Reflect.get(tt, kk, tt);
              if (kk !== "subscribe") return typeof vv === "function" ? vv.bind(tt) : vv;
              return (s: any) => {
                const sub = tt.subscribe(s);
                return new Proxy(sub, {
                  get(st, sk) {
                    const sv = Reflect.get(st, sk, st);
                    if (sk !== "recvGroup") return typeof sv === "function" ? sv.bind(st) : sv;
                    return async () => {
                      const g = await st.recvGroup();
                      if (!g) return g;
                      return new Proxy(g, {
                        get(gt, gk) {
                          const gv = Reflect.get(gt, gk, gt);
                          if (gk !== "readFrameIndex") return typeof gv === "function" ? gv.bind(gt) : gv;
                          return async (...a: any[]) => {
                            const f = await gt.readFrameIndex(...a);
                            if (f && f.index === 1 && corrupt > 0) {
                              corrupt--;
                              return { ...f, index: 7 };
                            }
                            return f;
                          };
                        },
                      });
                    };
                  },
                });
              };
            },
          });
        };
      },
    }),
  );
  videoPhysical = String(await w.c.consume(epoch as any).name("video"));
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied"), "manifest", WAIT);
  const video = await w.mirrored("video");
  await until(() => w.dec.policy.inspect().tracks.some((t) => t.name === "video"), "video tracked", WAIT);
  w.write("video", 60_000, 3).finish();
  await until(() => w.events.some((e) => e.kind === "track_failed" && e.track === "video"), "video auth failure", WAIT);
  const failed = w.events.find((e) => e.kind === "track_failed")!;
  assert.deepEqual(failed, { kind: "track_failed", track: "video", error: "Failure:authentication", action: "resubscribe" });
  // Frame 0 delivered before the failure; the resubscription re-offers the group from 0: the
  // retained mark refuses index 0 as duplicate and continues strictly above it.
  //
  // The rest of the group is read before a newer group is written (mjolnir-rurh.9.15). Written
  // while the resubscription was still on its way, group 61000 raced it to the reader, and when
  // the newer group won the older one was rightly given up, twice over. These tracks have the
  // pin's default max age, zero, so a mirror reader's delay budget is zero and the pin wakes a
  // reader holding 60000 with StreamCode.Old once a successor exists (`Subscriber.#staleAt`,
  // track.ts): that was the failure seen. And with a max age that keeps the group, C1 refuses
  // its remaining frames as too_old, because 60000 is 1000 keys below a mark at 61000 and
  // video's window is 120. Which group wins is the scheduler's choice, so the test does not ask.
  const got = await readFrames(video, 3, WAIT);
  w.write("video", 61_000, 1).finish();
  got.push(...(await readFrames(video, 1, WAIT)));
  assert.deepEqual(got.map((s) => s.split(":").slice(2, 4).join(":")), ["60000:0", "60000:1", "60000:2", "61000:0"]);
  assert.ok(w.events.some((e) => e.kind === "frame_refused" && e.track === "video" && e.result === "duplicate"));
  const t = w.dec.policy.inspect().tracks.find((x) => x.name === "video")!;
  assert.equal(t.resubs, 1); // charged exactly once
  assert.equal(w.events.filter((x) => x.kind === "accepted").length, 1); // never un-accepted
  b.retire();
  w.dec.close();
  clock.stop();
});

test("B06 second device: greater epoch under the same label is accepted, lower state released", async () => {
  const w = await world();
  const e1 = await w.startPublisher();
  w.dec.announce(w.rel(e1.epoch));
  await until(() => w.events.some((e) => e.kind === "accepted" && e.epoch === e1.epoch), "E1");
  await sleep(5); // UUIDv7 ordering
  const e2 = await w.startPublisher();
  assert.ok(e2.epoch > e1.epoch);
  w.dec.announce(w.rel(e2.epoch));
  await until(() => w.events.some((e) => e.kind === "accepted" && e.epoch === e2.epoch), "E2");
  assert.equal(w.dec.applied(e1.epoch), undefined);
  const video = await w.mirrored("video");
  w.write("video", 70_000, 1).finish();
  assert.equal((await readFrames(video, 1)).length, 1);
  e1.b.retire();
  e2.b.retire();
  w.dec.close();
});

test("B07 teardown: publisher retire ends the instance; reader close withdraws the mirror", async () => {
  const w = await world();
  const { b, epoch } = await w.startPublisher();
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied"), "manifest");
  b.retire();
  await until(() => w.events.some((e) => e.kind === "instance_ended" && e.epoch === epoch), "instance ended");
  // Same epoch accepted again keeps its state (no second acceptance after retire, epoch gone).
  w.dec.close();
  assert.equal(await follow(w.subLocal, w.mirrorPath, 100), undefined);
});

test("B08 resubscription budget: 6 charged restarts, then unavailable_retryable; instance stays accepted", async () => {
  const w = await world();
  const { b, epoch } = await w.startPublisher();
  const physical = String(await w.c.consume(epoch as any).name("video"));
  // Every frame of the video track fails authentication (index rewritten): a hostile relay.
  w.setEdit((remote: any) => editTrack(remote, () => physical, (f) => f && { ...f, index: f.index + 1 }));
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied"), "manifest");
  w.write("video", 80_000, 1).finish();
  await until(() => w.events.some((e) => e.kind === "track_failed" && e.action === "unavailable_retryable"), "exhausted", 6000);
  const fails = w.events.filter((e) => e.kind === "track_failed" && e.track === "video");
  assert.deepEqual(fails.map((e: any) => e.action), [...Array(6).fill("resubscribe"), "unavailable_retryable"]);
  assert.equal(w.dec.policy.inspect().tracks.find((t) => t.name === "video")!.resubs, 6);
  assert.equal(w.dec.policy.status.playback, "ready");
  assert.equal(w.events.filter((e) => e.kind === "accepted").length, 1);
  assert.equal(w.dec.policy.inspect().bars.length, 0); // a track failure never bars the epoch
  b.retire();
  w.dec.close();
});

test("B09 same epoch accepted again: same generation, marks and mirror survive", async () => {
  const w = await world();
  const { b, epoch } = await w.startPublisher();
  const manifestPhysical = String(await w.c.consume(epoch as any).name("bridge.tracks"));
  // The first connection's manifest ends after two groups (transport end of the accepted instance).
  let connections = 0;
  w.setEdit((remote: any) => (++connections === 1 ? editTrack(remote, () => manifestPhysical, (f) => f, { n: 2 }) : remote));
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied"), "manifest");
  const video = await w.mirrored("video");
  w.write("video", 90_000, 2).finish();
  assert.equal((await readFrames(video, 2)).length, 2);
  const markOf = () => w.dec.policy.inspect().tracks.find((t) => t.name === "video")?.mark;
  await until(() => markOf()?.group === 90_000n && markOf()?.index === 1, "video mark 90000:1");
  const gateBefore = w.dec.applied(epoch)!;
  await until(() => w.events.some((e) => e.kind === "instance_ended"), "instance ended", 6000);
  await until(() => w.events.filter((e) => e.kind === "accepted" && e.epoch === epoch).length === 2, "re-accepted", 6000);
  // Marks and the manifest gate are the epoch's, not the session's: nothing reset on re-acceptance.
  assert.deepEqual(markOf(), { group: 90_000n, index: 1 });
  assert.ok(w.dec.applied(epoch)! >= gateBefore);
  assert.equal(w.dec.policy.inspect().tracks.find((t) => t.name === "video")!.resubs, 0); // new session start is free
  w.write("video", 91_000, 1).finish();
  const got = await readFrames(video, 1);
  assert.ok(got[0].includes(":video:91000:0:"), got.join());
  assert.deepEqual(markOf(), { group: 91_000n, index: 0 });
  assert.ok(connections >= 2);
  b.retire();
  w.dec.close();
});

test("B10 a manifest group carrying a second frame: index 1 is refused, first snapshot stands", async () => {
  const w = await world();
  const generation = w.c.produce();
  const route = w.relay.route(w.abs(generation.epoch), { hidden: true, instance: { id: Epoch.instance(generation.epoch), epoch: 0n } });
  const bc = new Broadcast.Producer(route.broadcast, generation);
  const manifest = await bc.createTrack("bridge.tracks", { timescale: Time.Timescale.MILLI });
  await bc.createTrack("video", { timescale: Time.Timescale.MILLI });
  route.announce();
  const g = manifest.createGroup(100n);
  await g.writeFrame(ms(100), enc.encode('{"video":{"timescale":1000,"maxAgeMs":null,"priority":0}}'));
  await g.writeFrame(ms(100), enc.encode('{"evil":{"timescale":1000,"maxAgeMs":null,"priority":0}}'));
  g.finish();
  w.dec.announce(w.rel(generation.epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_refused"), "second frame refused");
  const refused = w.events.find((e) => e.kind === "manifest_refused") as any;
  assert.equal(refused.reason, "index_nonzero");
  const applied = w.events.filter((e) => e.kind === "manifest_applied") as any[];
  assert.deepEqual(applied.map((e) => e.names), [["video"]]);
  route.withdraw();
  w.dec.close();
});
