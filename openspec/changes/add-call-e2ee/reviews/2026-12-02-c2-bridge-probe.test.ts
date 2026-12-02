// Independent review observations of exact 01be6994 + 5ede896c.
// These assert existing defects; repair should invalidate these observations. Bun, local only.
// C2 bridge integration on the actual pinned adapter: real @moq/e2ee/@moq/net (moq 4a6f522),
// in-process origins standing in for local pages and the relay. No network, browser or codec.
import { test } from "bun:test";
import assert from "node:assert/strict";
import { Origin, Path, Time } from "../../../../clients/call-crypto/node_modules/@moq/net/src/index.ts";
import { Duration } from "../../../../clients/call-crypto/node_modules/@moq/clock/src/index.ts";
import { Broadcast, Credential, Epoch } from "../../../../clients/call-crypto/node_modules/@moq/e2ee/src/index.ts";
import { DecryptBridge, EncryptBridge, type BridgeEvent } from "../../../../clients/call-crypto/bridge.ts";
import { InstancePolicy } from "../../../../clients/call-crypto/reader-policy.ts";

const enc = new TextEncoder();
const ms = (x: number) => Time.Timestamp.fromMillis(x);
const SUB = { delay: { max: Duration.millis(60_000) } };
const ROOM = Path.from("t/owner/room");
const LABEL = "alice";
const MARK = "PLAINTEXT-MARKER";
const sleep = (n: number) => new Promise((r) => setTimeout(r, n));
async function until(cond: () => boolean | Promise<boolean>, what: string, limit = 4000) {
  const end = Date.now() + limit;
  while (!(await cond())) {
    if (Date.now() > end) throw new Error(`timeout: ${what}`);
    await sleep(10);
  }
}
const cred = (secret = 17) =>
  new Credential({ context: enc.encode(`mjolnir-call/v1/fixture/room/${LABEL}`), kid: 1, secret: new Uint8Array(32).fill(secret) });
async function follow(origin: Origin.Producer, path: Path.Valid, limit = 2000) {
  const req = origin.follow(path);
  const end = Date.now() + limit;
  for (;;) {
    const f = req.active.peek();
    if (f) return f;
    if (Date.now() > end) return undefined;
    await Promise.race([req.active.changed(), sleep(20)]);
  }
}

async function world(opts: { tracks?: Record<string, number | null>; refreshMs?: number } = {}) {
  const relay = new Origin.Producer();
  const pubLocal = new Origin.Producer();
  const subLocal = new Origin.Producer();
  const c = cred();
  const opaque = String(await c.path("call"));
  const rel = (epoch: string) => `${LABEL}/${opaque}/${epoch}`;
  const abs = (epoch: string) => Path.join(ROOM, Path.from(rel(epoch)));
  const localPath = Path.from("local/cam");
  const plain = pubLocal.route(localPath, { hidden: true });
  const local: Record<string, any> = {};
  const scales: Record<string, number | null> = { ...(opts.tracks ?? { video: 1000, "catalog.json": 1000 }) };
  for (const [n, ts] of Object.entries(opts.tracks ?? { video: 1000, "catalog.json": 1000 }))
    local[n] = plain.broadcast.createTrack(n, { timescale: ts as Time.Timescale | null });
  plain.announce();
  const pubEvents: BridgeEvent[] = [];
  const startPublisher = async (credential = c, refreshMs = opts.refreshMs ?? 50) => {
    const generation = credential.produce();
    const b = new EncryptBridge({ local: pubLocal, localPath, relay, path: abs(generation.epoch), generation, refreshMs, report: (e) => pubEvents.push(e) });
    await b.start();
    return { b, generation, epoch: generation.epoch as string };
  };
  const events: BridgeEvent[] = [];
  const mirrorPath = Path.from("mirror/alice");
  let connectEdit: ((remote: any, epoch: string) => any) | undefined;
  const dec = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: LABEL, opaque }),
    credential: c,
    connect: async (epoch) => {
      const r = await follow(relay, abs(epoch), 300);
      return r && connectEdit ? connectEdit(r, epoch) : r;
    },
    local: subLocal,
    localPath: mirrorPath,
    report: (e) => events.push(e),
  });
  let seq = 0;
  const write = (name: string, start: number, frames: number, tag = MARK) => {
    const g = local[name].createGroup(BigInt(start));
    for (let i = 0; i < frames; i++) g.writeFrame({ payload: enc.encode(`${tag}:${name}:${start}:${i}:${seq++}`), timestamp: local[name].info?.timescale === null || scales[name] === null ? Time.Timestamp.unscaled(start) : ms(start + i) });
    return g;
  };
  const mirrored = async (name: string) => {
    const m = await follow(subLocal, mirrorPath);
    assert.ok(m, "mirror announced");
    return m!.track(name).subscribe(SUB);
  };
  return { relay, pubLocal, subLocal, c, opaque, rel, abs, plain, local, startPublisher, dec, events, pubEvents, write, mirrored, mirrorPath, setEdit: (f: any) => (connectEdit = f) };
}
const dec = new TextDecoder();
const js = (v: unknown) => JSON.stringify(v, (_, x) => (typeof x === "bigint" ? String(x) : x));
async function readFrames(sub: any, n: number, limit = 3000) {
  const out: string[] = [];
  const end = Date.now() + limit;
  while (out.length < n) {
    if (Date.now() > end) throw new Error(`mirror read timeout after ${out.length}/${n}: ${out.join(" | ")}`);
    const g = await Promise.race([sub.recvGroup(), sleep(limit).then(() => undefined)]);
    if (!g) throw new Error(`mirror track ended after ${out.length}`);
    for (let f = await g.readFrame(); f; f = await g.readFrame()) out.push(dec.decode(f.payload));
  }
  return out;
}

/** Transport model under the reader: rewrite frames of one physical track via `edit`. */
function editTrack(remote: any, physical: () => string, edit: (f: any) => any, endAfterGroups?: { n: number }) {
  const b = (t: any, k: PropertyKey) => ((v) => (typeof v === "function" ? v.bind(t) : v))(Reflect.get(t, k, t));
  return new Proxy(remote, {
    get(t, k) {
      if (k !== "track") return b(t, k);
      return (name: string) => {
        const tr = t.track(name);
        if (name !== physical()) return tr;
        return new Proxy(tr, {
          get(tt, kk) {
            if (kk !== "subscribe") return b(tt, kk);
            return (x: any) =>
              new Proxy(tt.subscribe(x), {
                get(st, sk) {
                  if (sk !== "recvGroup") return b(st, sk);
                  return async () => {
                    if (endAfterGroups && endAfterGroups.n-- <= 0) return undefined;
                    const g = await st.recvGroup();
                    if (!g) return g;
                    return new Proxy(g, {
                      get(gt, gk) {
                        if (gk !== "readFrameIndex") return b(gt, gk);
                        return async (...a: any[]) => edit(await gt.readFrameIndex(...a));
                      },
                    });
                  };
                },
              });
          },
        });
      };
    },
  });
}


test("R2 snapshot churn allocates mirrors beyond C1 cap", async () => {
 const w=await world(); const generation=w.c.produce();
 const route=w.relay.route(w.abs(generation.epoch),{hidden:true});
 const bc=new Broadcast.Producer(route.broadcast,generation);
 const manifest=await bc.createTrack("bridge.tracks",{timescale:Time.Timescale.MILLI}); route.announce();
 w.dec.announce(w.rel(generation.epoch));
 for(let batch=0;batch<5;batch++) {
  const snap=Object.fromEntries(Array.from({length:32},(_,i)=>[`t${batch*32+i}`,{timescale:1000,maxAgeMs:null,priority:0}]));
  const g=manifest.createGroup(BigInt(100+batch));await g.writeFrame(ms(100+batch),enc.encode(JSON.stringify(snap)));g.finish();
  await until(()=>w.dec.applied(generation.epoch)===BigInt(100+batch),"snapshot");
 }
 const mirror=(await follow(w.subLocal,w.mirrorPath))!; const listing=mirror.tracks();let count=0;
 for(let e=await listing.next();e&&e.kind!=="synced";e=await listing.next()) if(e.kind==="added")count++;
 assert.equal(count,160);assert.equal(w.dec.policy.inspect().tracks.length,128);
 console.log("R2 confirmed: 160 mirror tracks versus 128 C1 tracks; every snapshot <=32");
 listing.close();w.dec.close();bc.close();route.withdraw();
});
test("R5 retire must stop old generation seal calls",async()=>{
 const w=await world({tracks:{video:1000},refreshMs:60000});const {b}=await w.startPublisher();
 await until(()=>b.snapshot.has('video'),'publisher sees video');
 const subtle=crypto.subtle;const original=subtle.encrypt.bind(subtle);let seals=0;
 subtle.encrypt=(...args:any[])=>{seals++;return (original as any)(...args);};
 try {
  const g=w.write('video',1234,1);await until(()=>seals>=1,'first seal');await sleep(30);
  b.retire();const before=seals;g.writeFrame({payload:enc.encode('AFTER RETIRE'),timestamp:ms(1235)});
  await sleep(100);console.log('R5 post-retire seals',seals-before);assert.equal(seals-before,1);g.finish();
 }finally{subtle.encrypt=original;b.retire();w.dec.close();}
});
