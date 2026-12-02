// C2 owned per-group read transaction repro (review 2f0c590d R1), pinned moq 4a6f522, public API only.
import assert from 'node:assert/strict';
import {Broadcast as NetBroadcast, Time} from '@moq/net';
import {Duration} from '@moq/clock';
import {Credential, Failure} from '@moq/e2ee';
const ms=(x:number)=>Time.Timestamp.fromMillis(x);
const MAXIDX=2**32-1;
const bind=(t:any,k:PropertyKey)=>{const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v};
type Slot={count:number,index?:number};
export class OwnedTrack{
 #fifo:Slot[]=[];#receiving=false;live=new Set<OwnedGroup>();#t:any;
 constructor(consuming:any,raw:any,name:string,readonly cap=128,readonly mutant?:'double'){
  const self=this;
  const sub=new Proxy(raw,{get(t,k){if(k!=='recvGroup')return bind(t,k);return async(o?:any)=>{const g=await t.recvGroup(o);if(!g)return g;
   const slot:Slot={count:0};self.#fifo.push(slot);
   return new Proxy(g,{get(gt,gk){if(gk!=='readFrameIndex')return bind(gt,gk);return async(ro?:any)=>{const f=await gt.readFrameIndex(ro);
    slot.count++;if(self.mutant==='double')slot.count++;if(f)slot.index=f.index;return f}}})}}});
  this.#t=consuming.consume(sub,name)}
 async recvGroup(){if(this.#receiving)throw new Error('busy');this.#receiving=true;
  try{const p=await this.#t.recvGroup();if(!p){assert.equal(this.#fifo.length,0);return undefined}
   if(this.#fifo.length!==1){p.close();this.#fifo.length=0;throw new Error('association')}
   const slot=this.#fifo.shift()!;
   if(this.live.size>=this.cap){p.close();throw new Error('cap')}
   const g=new OwnedGroup(p,slot,this);this.live.add(g);return g}finally{this.#receiving=false}}
 close(){for(const g of this.live)g.close();this.#t.close()}
}
export class OwnedGroup{
 #busy=false;#gen=0;#closed=false;
 constructor(private p:any,private slot:Slot,private owner:OwnedTrack){}
 async read():Promise<{index:number,timestamp:any,plaintext:Uint8Array}|undefined>{
  if(this.#closed)throw new Error('closed');if(this.#busy)throw new Error('busy');
  this.#busy=true;const gen=this.#gen;this.slot.count=0;this.slot.index=undefined;
  try{const f=await this.p.readFrame();
   if(gen!==this.#gen||this.#closed)throw new Error('cancelled');
   if(!f){return undefined}
   const i=this.slot.index;
   if(this.slot.count!==1||i===undefined||!Number.isInteger(i)||i<0||i>MAXIDX)throw new Error('fail-closed');
   return {index:i,timestamp:f.timestamp,plaintext:f.plaintext.slice()}}
  finally{this.slot.count=0;this.slot.index=undefined;this.#busy=false}}
 close(){if(this.#closed)return;this.#gen++;this.#closed=true;this.p.close();this.owner.live.delete(this)}
}
// ---- harness ----
const cred=()=>new Credential({context:new TextEncoder().encode('mjolnir-call/v1/fixture/r1/alice'),kid:1,secret:new Uint8Array(32).fill(17)});
const subscribe=(n:any)=>n.subscribe({delay:{max:Duration.millis(120000)}});
async function setup(starts=[2000],n=5,finish=true){const c=cred(),g=c.produce(),net=new NetBroadcast.Producer().createTrack(await g.name('video'),{timescale:Time.Timescale.MILLI,maxAge:null});
 const w=await g.produce(net,'video');const outs=[];for(const s of starts){const o=w.appendGroup(ms(s));for(let i=0;i<n;i++)await o.writeFrame(ms(s+i),new Uint8Array([s/1000,i]));if(finish)o.finish();outs.push(o)}
 return {c,g,net,w,outs,consuming:c.consume(g.epoch)}}
const R:any={};
const rejects=(p:Promise<any>,m:string)=>assert.rejects(p,(e:any)=>e.message===m||e.code===m);
{const s=await setup();const t=new OwnedTrack(s.consuming,subscribe(s.net),'video');const g=(await t.recvGroup())!;const got=[];
 for(let i=0;i<5;i++)got.push((await g.read())!.index);assert.deepEqual(got,[0,1,2,3,4]);assert.equal(await g.read(),undefined);R.full=got;t.close()}
{const s=await setup();const raw=subscribe(s.net);const t=new OwnedTrack(s.consuming,new Proxy(raw,{get(tt,k){if(k!=='recvGroup')return bind(tt,k);return async()=>{const gg=await tt.recvGroup();for(let i=0;i<2;i++)assert(gg.tryReadFrame());return gg}}}),'video');
 const g=(await t.recvGroup())!;const got=[];for(let i=0;i<3;i++){const f=(await g.read())!;assert.equal(f.plaintext[1],f.index);got.push(f.index)}R.resumed=got;assert.deepEqual(got,[2,3,4]);t.close()}
{// interleaved groups: the 4c77a78a shared-tap failure case
 const s=await setup([2000,4000]);const t=new OwnedTrack(s.consuming,subscribe(s.net),'video');const A=(await t.recvGroup())!,B=(await t.recvGroup())!;
 assert.equal((await B.read())!.index,0);assert.equal((await B.read())!.index,1);
 const [a,b]=await Promise.all([A.read(),B.read()]);assert.deepEqual([a!.index,a!.plaintext[1],b!.index,b!.plaintext[1]],[0,0,2,2]);
 const more=await Promise.all([A.read(),B.read(),A.read().catch(e=>e.message)]);assert.equal(more[2],'busy');assert.deepEqual([more[0]!.index,more[1]!.index],[1,3]);
 assert.equal((await A.read())!.index,2);R.interleaved='A0,B2 then A1,B3; overlapping same-group read busy, no frame consumed';t.close()}
{// cancel while raw read waits; late frame never exposed
 const s=await setup([2000],1,false);const t=new OwnedTrack(s.consuming,subscribe(s.net),'video');const g=(await t.recvGroup())!;
 assert.equal((await g.read())!.index,0);const pending=g.read().then(v=>({v}),e=>({e:e.message}));g.close();await s.outs[0].writeFrame(ms(2001),new Uint8Array([2,1]));
 const r:any=await pending;assert(!('v' in r)||r.v===undefined,'late completion exposed');assert.equal(t.live.size,0);R.cancelWait=r;t.close()}
{// decrypt/authentication failure: renumbering transport, no tuple, slot cleared
 const s=await setup();const raw=subscribe(s.net);const t=new OwnedTrack(s.consuming,new Proxy(raw,{get(tt,k){if(k!=='recvGroup')return bind(tt,k);return async()=>{const gg=await tt.recvGroup();
  return new Proxy(gg,{get(x,y){if(y!=='readFrameIndex')return bind(x,y);return async()=>{const f=await x.readFrameIndex();return f&&{...f,index:f.index+1}}}})}}}),'video');
 const g=(await t.recvGroup())!;await rejects(g.read(),'authentication');R.authFail='authentication, no tuple';t.close()}
{// pin mutant: double underlying read fails closed
 const s=await setup();const t=new OwnedTrack(s.consuming,subscribe(s.net),'video',128,'double');const g=(await t.recvGroup())!;await rejects(g.read(),'fail-closed');R.doubleRead='fail-closed';t.close()}
{// live-consumer cap and overlapping recvGroup
 const s=await setup([2000,4000,6000]);const t=new OwnedTrack(s.consuming,subscribe(s.net),'video',2);
 const [x,y]=await Promise.all([t.recvGroup(),t.recvGroup().catch(e=>e.message)]);assert(x);assert.equal(y,'busy');
 assert(await t.recvGroup());await rejects(t.recvGroup(),'cap');assert.equal(t.live.size,2);R.cap='2 live, third refused; concurrent recvGroup busy';t.close()}
{// close then resubscribe with the SAME consuming generation; old late completion cannot act
 const s=await setup([2000],5);const t1=new OwnedTrack(s.consuming,subscribe(s.net),'video');const g1=(await t1.recvGroup())!;
 assert.equal((await g1.read())!.index,0);assert.equal((await g1.read())!.index,1);g1.close();t1.close();await rejects(g1.read(),'closed');
 const t2=new OwnedTrack(s.consuming,subscribe(s.net),'video');const g2=(await t2.recvGroup())!;const got=[];for(let i=0;i<5;i++)got.push((await g2.read())!.index);
 assert.deepEqual(got,[0,1,2,3,4]);R.resubscribe='same consuming generation; raw re-offer from 0 is C1 policy refusal of <=1, not adapter renumbering';t2.close()}
console.log(JSON.stringify({pin:'moq 4a6f522483168ace392718d68b58a402533c897d',internalCalls:0,...R}));console.log('OWNED-READER PASS');
