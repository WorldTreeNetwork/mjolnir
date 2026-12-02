// Run: bun run <this file> /tmp/c2-review-774a/clients/call-crypto
// Observation probes: assert the observed defects, not acceptance. No product edits.
import assert from 'node:assert/strict';
const root = process.argv[2];
const { world, until, sleep, editTrack, js } = await import(`${root}/pinned-support.ts`);
const { OwnedGroup } = await import(`${root}/owned-reader.ts`);
const { Time, Error: NetError, StreamCode } = await import(`${root}/node_modules/@moq/net/src/index.ts`);
const { Failure } = await import(`${root}/node_modules/@moq/e2ee/src/index.ts`);
for (const [label, error] of [
  ['old', new NetError.Stream(StreamCode.Old)],
  ['generic', new Error('transport broke')],
  ['forged52', new Error('remote error: 52')],
  ['oversize', new Failure('oversize')],
  ['exhausted', new Failure('exhausted')],
]) {
  const original = OwnedGroup.prototype.read;
  const seen = new WeakSet();
  OwnedGroup.prototype.read = async function() {
    if (this.start === 10000n && seen.has(this)) throw error;
    const f = await original.call(this);
    if (this.start === 10000n && f) seen.add(this);
    return f;
  };
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch } = await w.startPublisher();
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.trackWindow('video') !== undefined, 'track');
    const sub = await w.mirrored('video');
    w.write('video', 10000, 1).finish();
    const g = await sub.recvGroup();
    assert.ok(await g.readFrame());
    await until(() => w.events.some((e:any) => e.kind === 'group_ended'), 'error report');
    const state = await Promise.race([g.readFrame().then(() => 'ended', () => 'rejected'), sleep(80).then(() => 'pending')]);
    assert.equal(state, 'pending');
    assert.equal(w.dec.policy.inspect().tracks.find((t:any) => t.name === 'video').resubs, 0);
    console.log(js({label, mirrorNextRead:state, events:w.events.filter((e:any) => e.kind === 'group_ended' || e.kind === 'track_failed')}));
    sub.close();
  } finally { await w.dec.close(); await b.retire(); OwnedGroup.prototype.read = original; }
}
// Real decrypt with altered unauthenticated transport timestamps. First frame cannot fit the
// authenticated 1e6 scale; the next frame is valid and should remain independently admissible.
for (const kind of ['overflow', 'unscaled', 'convert']) {
  const w = await world({ tracks: { video: 1000000 } });
  const { b, epoch, generation } = await w.startPublisher();
  const physical = String(await generation.name('video'));
  w.setEdit((remote:any) => editTrack(remote, () => physical, (f:any) => {
    if (!f || f.index !== 0) return f;
    return {...f, timestamp: kind === 'overflow' ? new Time.Timestamp(Number.MAX_SAFE_INTEGER, Time.Timescale.SECOND) : kind === 'unscaled' ? Time.Timestamp.unscaled(10000n) : Time.Timestamp.fromMillis(10)};
  }));
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.trackWindow('video') !== undefined, 'track');
    w.write('video', 10000, 2).finish();
    await sleep(100);
    const track = w.dec.policy.inspect().tracks.find((t:any) => t.name === 'video');
    const events = w.events.filter((e:any) => ['group_ended','frame_refused','track_failed'].includes(e.kind));
    if (kind === 'overflow') { assert.equal(track.mark, undefined); assert.ok(events.some((e:any) => e.kind === 'group_ended')); }
    else assert.equal(track.mark.index, 1);
    console.log(js({kind,track,events}));
  } finally { await w.dec.close(); await b.retire(); }
}
// Message spoof cannot override the typed authentication classification.
{
 const original = OwnedGroup.prototype.read;
 const error = new Failure('authentication'); error.message = 'remote error: 52';
 OwnedGroup.prototype.read = async function() { if (this.start === 10000n) throw error; return original.call(this); };
 const w = await world({tracks:{video:1000}}); const {b,epoch}=await w.startPublisher();
 try {
  w.dec.announce(w.rel(epoch)); await until(()=>w.dec.trackWindow('video')!==undefined,'track');
  w.write('video',10000,1).finish();
  await until(()=>w.events.some((e:any)=>e.kind==='track_failed'),'typed auth charged');
  assert.ok(!w.events.some((e:any)=>e.kind==='group_ended'));
  console.log(js({kind:'authentication with forged 52 text',events:w.events.filter((e:any)=>e.kind==='track_failed')}));
 } finally { await w.dec.close(); await b.retire(); OwnedGroup.prototype.read=original; }
}
