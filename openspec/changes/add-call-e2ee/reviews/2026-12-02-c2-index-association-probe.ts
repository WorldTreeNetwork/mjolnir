// Independent review probe. Run with the exact pinned @moq workspace packages.
// C2 frame-index hook repro against pinned moq 4a6f522 public API only (no @internal call).
// The adapter owns the NetTrack.Subscriber it passes to the public e2ee Track.Consumer, so it can
// observe the transport index that the pinned Group.Consumer uses for the AEAD nonce.
import assert from 'node:assert/strict';
import {Broadcast as NetBroadcast, Time} from '@moq/net';
import {Duration} from '@moq/clock';
import {Credential, Failure} from '@moq/e2ee';
const ms=(x:number)=>Time.Timestamp.fromMillis(x);
const cred=()=>new Credential({context:new TextEncoder().encode('mjolnir-call/v1/fixture/r1/alice'),kid:1,secret:new Uint8Array(32).fill(17)});
const bind=(t:any,k:PropertyKey)=>{const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v};
type Tap={last?:number};
// Wrap one raw group: record the index readFrameIndex returns. Consumer reads serially (#tail),
// so the recorded index is the one opened for the frame the same readFrame resolves with.
function tapGroup(raw:any,tap:Tap,shift=0){return new Proxy(raw,{get(t,k){
 if(k==='readFrameIndex')return async(o?:any)=>{const f=await t.readFrameIndex(o);if(f){tap.last=f.index;return shift?{...f,index:f.index+shift}:f}return f};
 return bind(t,k)}})}
function tapSub(sub:any,tap:Tap,opts:{skip?:number,shift?:number}={}){return new Proxy(sub,{get(t,k){
 if(k==='recvGroup')return async(o?:any)=>{const g=await t.recvGroup(o);if(!g)return g;
  for(let i=0;i<(opts.skip??0);i++)assert(g.tryReadFrame(),'resume pre-drain'); // stand-in for a relay resuming above 0
  return tapGroup(g,tap,opts.shift)};
 return bind(t,k)}})}
// Product shape: commit the index only when readFrame resolves with an authenticated frame.
async function read(group:any,tap:Tap){tap.last=undefined;const f=await group.readFrame();if(!f)return undefined;
 assert.notEqual(tap.last,undefined);return {index:tap.last!,timestamp:f.timestamp,plaintext:f.plaintext}}
async function setup(){const c=cred(),g=c.produce(),net=new NetBroadcast.Producer().createTrack(await g.name('video'),{timescale:Time.Timescale.MILLI,maxAge:null});
 const w=await g.produce(net,'video');const out=w.appendGroup(ms(2000));for(let i=0;i<5;i++)await out.writeFrame(ms(2000+i),new Uint8Array([i]));
 return {c,g,net,w,out}}
const sub=(n:any)=>n.subscribe({delay:{max:Duration.millis(120000)}});
const results:any={};
{ // 1: full group, public path yields authenticated indices 0..4
 const {c,g,net,w,out}=await setup();const tap:Tap={};const t=c.consume(g.epoch).consume(tapSub(sub(net),tap),'video');
 const grp=await t.recvGroup();assert(grp);const got=[];for(let i=0;i<5;i++){const f=await read(grp,tap);assert(f);assert.equal(f.plaintext[0],f.index);got.push(f.index)}
 assert.deepEqual(got,[0,1,2,3,4]);t.close();out.finish();w.finish();results.fullGroup=got}
{ // 2: resumed above 0: indices 2..4, never renumbered to 0
 const {c,g,net,w,out}=await setup();const tap:Tap={};const t=c.consume(g.epoch).consume(tapSub(sub(net),tap,{skip:2}),'video');
 const grp=await t.recvGroup();assert(grp);const got=[];for(let i=0;i<3;i++){const f=await read(grp,tap);assert(f);assert.equal(f.plaintext[0],f.index);got.push(f.index)}
 assert.deepEqual(got,[2,3,4]);t.close();out.finish();w.finish();results.resumed=got}
{ // 3: index is authenticated: a transport that renumbers (shift -2) fails to open, no frame
 const {c,g,net,w,out}=await setup();const tap:Tap={};const t=c.consume(g.epoch).consume(tapSub(sub(net),tap,{skip:2,shift:-2}),'video');
 const grp=await t.recvGroup();assert(grp);await assert.rejects(read(grp,tap),(e:any)=>e instanceof Failure&&e.code==='authentication');
 t.close();out.finish();w.finish();results.renumberRejected='authentication'}
console.log(JSON.stringify({pin:'moq 4a6f522483168ace392718d68b58a402533c897d',internalCalls:0,...results}));
console.log('INDEX-TAP PASS');
{
 const {c,g,net,w,out}=await setup();const tap:Tap={};const t=c.consume(g.epoch).consume(tapSub(sub(net),tap),'video');
 const first=await t.recvGroup();assert(first);
 // Different valid indices make contamination visible; the first consumer remains open.
 const secondOut=w.appendGroup(ms(3000));for(let i=0;i<3;i++)await secondOut.writeFrame(ms(3000+i),new Uint8Array([i]));
 const second=await t.recvGroup();assert(second);
 await read(second,tap);await read(second,tap);
 const got=await Promise.all([read(first,tap),read(second,tap)]);
 console.log('CROSS_GROUP',JSON.stringify(got.map(f=>({reported:f!.index,actual:f!.plaintext[0]}))));
 assert(got.some(f=>f!.index!==f!.plaintext[0]),'expected shared-slot contamination');
 t.close();out.finish();secondOut.finish();w.finish();
}
{
 const {c,g,net,w,out}=await setup();const tap:Tap={};const t=c.consume(g.epoch).consume(tapSub(sub(net),tap),'video');
 const group=await t.recvGroup();assert(group);
 const got=await Promise.all([read(group,tap),read(group,tap),read(group,tap)]);
 console.log('SAME_GROUP',JSON.stringify(got.map(f=>({reported:f!.index,actual:f!.plaintext[0]}))));
 t.close();out.finish();w.finish();
}
