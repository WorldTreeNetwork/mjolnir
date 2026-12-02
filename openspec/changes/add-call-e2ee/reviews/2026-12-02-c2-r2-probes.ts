// Independent observations of 5f6fac0c. These assert defects, not desired behavior.
// Run: bun test ./openspec/changes/add-call-e2ee/reviews/2026-12-02-c2-r2-probes.ts
import {test} from 'bun:test';
import assert from 'node:assert/strict';
import {Origin,Path,Broadcast as NetBroadcast,Time} from '../../../../clients/call-crypto/node_modules/@moq/net/src/index.ts';
import {Broadcast} from '../../../../clients/call-crypto/node_modules/@moq/e2ee/src/index.ts';
import {EncryptBridge,DecryptBridge} from '../../../../clients/call-crypto/bridge.ts';
import {InstancePolicy} from '../../../../clients/call-crypto/reader-policy.ts';
import {encodeManifest} from '../../../../clients/call-crypto/manifest.ts';
import {world,cred,enc,ms,sleep,until,follow,editTrack} from '../../../../clients/call-crypto/pinned-support.ts';
const meta={timescale:1000,maxAgeMs:null,priority:0};
const bound=(t:any,k:PropertyKey)=>{const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v};

test('Q1 timed-out connect operations accumulate and close cannot settle until caller releases them',async()=>{
 const c=cred(),opaque=String(await c.path('call'));let now=0,deadline:(()=>void)|undefined;
 const releases:Array<(x:undefined)=>void>=[];
 const d=new DecryptBridge({credential:c,policy:new InstancePolicy({profile:'moq-e2ee-01-wip',kid:1,label:'alice',opaque}),local:new Origin.Producer(),localPath:Path.from('mirror'),now:()=>now,
  connect:()=>new Promise(r=>releases.push(r)),timers:{set(fn,ms){if(ms===1501)deadline=fn;return fn},clear(){}}});
 for(let i=1;i<=20;i++){
  const p=`alice/${opaque}/${i.toString(16).padStart(8,'0')}-0000-7000-8000-000000000000`;
  d.announce(p);now+=1501;deadline!();d.withdraw(p);now+=60000;
 }
 assert.equal(releases.length,20);assert.equal(d.load.tasks,20);
 const closing=d.close();assert.equal(await Promise.race([closing,sleep(30).then(()=> 'pending')]),'pending');
 console.log('Q1 20 timed-out connections remain pending; close pending');
 for(const r of releases)r(undefined);assert.equal(await closing,true);
});

test('Q2 manifest refresh queues unbounded owned tasks behind one held encryption',async()=>{
 const w=await world({tracks:{}});const generation=w.c.produce();let tick:(()=>void)|undefined;
 const b=new EncryptBridge({local:w.pubLocal,localPath:Path.from('local/cam'),relay:w.relay,path:w.abs(generation.epoch),generation,timers:{set(fn){tick=fn;return fn},clear(){}}});
 await b.start();await sleep(30);
 const subtle=crypto.subtle as any,original=subtle.encrypt;let release!:()=>void;const gate=new Promise<void>(r=>release=r);let seals=0;
 subtle.encrypt=async(...args:any[])=>{seals++;await gate;return original.apply(subtle,args)};
 try{
  tick!();await until(()=>seals===1,'held manifest seal');
  for(let i=0;i<200;i++)tick!();
  assert.ok(b.load.tasks>=201);assert.equal(seals,1);
  console.log('Q2 manifest tasks',b.load.tasks,'with one encryption held and zero media copies');
  const retired=b.retire();release();assert.equal(await retired,true);
 }finally{release();subtle.encrypt=original;await b.retire();await w.dec.close()}
});

test('Q3 parking discards the actual mirror while retaining its replay mark',async()=>{
 const w=await world({tracks:{}});const gen=w.c.produce();const route=w.relay.route(w.abs(gen.epoch),{hidden:true});const bc=new Broadcast.Producer(route.broadcast,gen);
 const manifest=await bc.createTrack('bridge.tracks',{timescale:Time.Timescale.MILLI});const video=await bc.createTrack('video',{timescale:Time.Timescale.MILLI});route.announce();w.dec.announce(w.rel(gen.epoch));
 async function snapshot(n:number,on:boolean){const g=manifest.createGroup(BigInt(n));await g.writeFrame(ms(n),encodeManifest(new Map(on?[['video',meta]]:[])));g.finish();await until(()=>w.dec.applied(gen.epoch)===BigInt(n),'snapshot')}
 await snapshot(100,true);const old=await w.mirrored('video');const group=video.createGroup(7000n);await group.writeFrame(ms(7000),enc.encode('frame0'));
 const og=(await old.recvGroup())!;assert.equal(new TextDecoder().decode((await og.readFrame())!.payload),'frame0');
 const mark=w.dec.policy.inspect().tracks.find(t=>t.name==='video')!.mark;
 await snapshot(101,false);assert.equal(await og.readFrame(),undefined);
 await snapshot(102,true);assert.deepEqual(w.dec.policy.inspect().tracks.find(t=>t.name==='video')!.mark,mark);
 const fresh=await w.mirrored('video');await group.writeFrame(ms(7001),enc.encode('frame1'));
 const fg=(await fresh.recvGroup())!;assert.equal(new TextDecoder().decode((await fg.readFrame())!.payload),'frame1');
 assert.equal(await og.readFrame(),undefined);
 console.log('Q3 old mirror group ended; replacement has only frame1, mark retains frame0');
 old.close();fresh.close();await w.dec.close();bc.close();route.withdraw();
});

test('Q4 probe LRU rebinds a spent generation for the identical epoch',async()=>{
 const c=cred(),gen=c.produce(),opaque=String(await c.path('call'));const net=new NetBroadcast.Producer(),bc=new Broadcast.Producer(net,gen);
 const out=await bc.createTrack('bridge.tracks',{timescale:Time.Timescale.MILLI});const g=out.createGroup(10n);await g.writeFrame(ms(10),enc.encode('{}'));g.finish();
 const physical=await gen.name('bridge.tracks');const empty=new NetBroadcast.Producer();let now=0;const events:any[]=[];const bindings:any[]=[];
 const credential=new Proxy(c,{get(t,k){if(k!=='consume')return bound(t,k);return (epoch:any)=>{const x=t.consume(epoch);if(epoch===gen.epoch)bindings.push(x);return x}}});
 const d=new DecryptBridge({credential,policy:new InstancePolicy({profile:'moq-e2ee-01-wip',kid:1,label:'alice',opaque}),local:new Origin.Producer(),localPath:Path.from('mirror'),now:()=>now,timers:{set(){},clear(){}},report:e=>events.push(e),connect:async epoch=>epoch===gen.epoch?editTrack(net.consume(),()=>physical,(f:any)=>{if(!f)return f;const payload=f.payload.slice();payload[0]^=1;return {...f,payload}}):empty.consume()});
 async function probe(epoch:string){const n=events.length,p=`alice/${opaque}/${epoch}`;d.announce(p);await until(()=>events.slice(n).some(e=>e.kind==='probe_failed'||e.kind==='probe_ended'),'probe');d.withdraw(p);now+=61000}
 await probe(gen.epoch);assert.equal(events.at(-1).kind,'probe_failed');
 for(let i=1;i<=256;i++)await probe(`${i.toString(16).padStart(8,'0')}-0000-7000-8000-000000000000`);
 await probe(gen.epoch);assert.equal(events.at(-1).kind,'probe_failed');assert.equal(bindings.length,2);assert.notEqual(bindings[0],bindings[1]);
 console.log('Q4 same bad-tag epoch decrypted with two distinct accounting generations after LRU eviction');
 await d.close();bc.close();empty.close();
});
