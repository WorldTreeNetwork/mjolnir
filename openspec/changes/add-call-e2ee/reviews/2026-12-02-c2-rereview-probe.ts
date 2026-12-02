// bun run <file> <archived clients/call-crypto directory>; no product edits.
import assert from "node:assert/strict";
const root = process.argv[2];
const { world, until, sleep } = await import(`${root}/pinned-support.ts`);
const { OwnedGroup } = await import(`${root}/owned-reader.ts`);
const { Error: NetError, StreamCode } = await import(`${root}/node_modules/@moq/net/src/index.ts`);
const { Failure } = await import(`${root}/node_modules/@moq/e2ee/src/index.ts`);
for (const [label, error] of [
  ["old", new NetError.Stream(StreamCode.Old)],
  ["transport", new Error("remote error: 52")],
  ["oversize", new Failure("oversize")],
  ["exhausted", new Failure("exhausted")],
  ["auth", new Failure("authentication")],
] as const) {
  const original = OwnedGroup.prototype.read;
  const seen = new WeakSet();
  let release!: () => void;
  const barrier = new Promise<void>(r => { release = r; });
  let fired = false;
  OwnedGroup.prototype.read = async function() {
    if (this.start === 10000n && seen.has(this) && !fired) {
      fired = true;
      await barrier;
      throw error;
    }
    const f = await original.call(this);
    if (this.start === 10000n && f) seen.add(this);
    return f;
  };
  const w = await world({tracks: {video:1000, audio:1000}});
  const {b, epoch} = await w.startPublisher();
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.trackWindow("video") !== undefined, "video");
    const sub = await w.mirrored("video");
    w.write("video",10000,2); // retained live group permits auth resume
    const g = await sub.recvGroup();
    assert.ok(await g.readFrame());
    const held = g.readFrame().then((f:any) => f ? "frame" : "ended", () => "rejected");
    assert.equal(await Promise.race([held, sleep(30).then(()=>"pending")]), "pending");
    release();
    const outcome = await Promise.race([held,sleep(2000).then(()=>"pending")]);
    assert.equal(outcome, label === "auth" ? "frame" : "rejected");
    const state = w.dec.policy.inspect().tracks.find((t:any)=>t.name === "video");
    assert.equal(state.resubs, label === "auth" ? 1 : 0);
    assert.deepEqual(state.mark,{group:10000n,index:label === "auth" ? 1 : 0});
    // An unrelated track still delivers after each error class, including exhaustion.
    const audio = await w.mirrored("audio");
    w.write("audio",20000,1).finish();
    const ag = await audio.recvGroup();
    assert.ok(await ag.readFrame());
    console.log(JSON.stringify({label, heldBeforeError:true,outcome,resubs:state.resubs,index:state.mark.index,audioDelivered:true}));
    audio.close(); sub.close();
  } finally { release(); OwnedGroup.prototype.read = original; await w.dec.close(); await b.retire(); }
}
