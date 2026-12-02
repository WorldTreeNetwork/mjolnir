// Independent exact-8782e100 probes. P1 asserts a remaining defect; P2/P3 assert repairs.
import {test} from 'bun:test';
import assert from 'node:assert/strict';
import {Origin,Path,Time} from '../../../../clients/call-crypto/node_modules/@moq/net/src/index.ts';
import {Broadcast} from '../../../../clients/call-crypto/node_modules/@moq/e2ee/src/index.ts';
import {DecryptBridge,EncryptBridge} from '../../../../clients/call-crypto/bridge.ts';
import {encodeManifest} from '../../../../clients/call-crypto/manifest.ts';
import {world,enc,ms,sleep,until} from '../../../../clients/call-crypto/pinned-support.ts';
const bound=(t:any,k:PropertyKey)=>{const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v};
const meta={timescale:1000,maxAgeMs:null,priority:0};

test('P1 replaced publisher pumps hide draining writes and bypass the per-track cap',async()=>{
 const w=await world({tracks:{video:1000},refreshMs:60000});const {b}=await w.startPublisher();
 await until(()=>b.snapshot.has('video'),'listed');await sleep(30);
 const subtle=crypto.subtle as any,original=subtle.encrypt;let release!:()=>void;const gate=new Promise<void>(r=>release=r);let seals=0;
 subtle.encrypt=async(...a:any[])=>{seals++;await gate;return original.apply(subtle,a)};
 try{
  for(let i=0;i<80;i++){
   const g=w.local.video.createGroup(BigInt(200000+i));g.writeFrame({payload:enc.encode('held'),timestamp:ms(200000+i)});
   await sleep(5);
   w.plain.broadcast.removeTrack('video');
   await until(()=>!b.snapshot.has('video'),'removed');
   w.local.video=w.plain.broadcast.createTrack('video',{timescale:Time.Timescale.MILLI});
   await until(()=>b.snapshot.has('video'),'relisted');
  }
  console.log('P1 after 80 replacements',JSON.stringify(b.load),'started seals',seals);
  assert.ok(b.load.tasks>=80);assert.equal(b.load.copies,0);
 }finally{const retired=b.retire();release();subtle.encrypt=original;assert.equal(await retired,true);await w.dec.close()}
});

test('P2 six transport reopens remain spent after same-epoch session replacement',async()=>{
 const w=await world({tracks:{}}),gen=w.c.produce();
 const route=w.relay.route(w.abs(gen.epoch),{hidden:true}),bc=new Broadcast.Producer(route.broadcast,gen);
 const manifest=await bc.createTrack('bridge.tracks',{timescale:Time.Timescale.MILLI});await bc.createTrack('video',{timescale:Time.Timescale.MILLI});
 const physical=await gen.name('bridge.tracks');let raw:any;
 w.setEdit((remote:any)=>new Proxy(remote,{get(t,k){if(k!=='track')return bound(t,k);return(n:string)=>n!==physical?t.track(n):new Proxy(t.track(n),{get(tt,kk){if(kk!=='subscribe')return bound(tt,kk);return(x:any)=>(raw=tt.subscribe(x))}})}}));
 route.announce();w.dec.announce(w.rel(gen.epoch));let seq=100;
 const snapshot=async(on:boolean)=>{const n=seq++,g=manifest.createGroup(BigInt(n));await g.writeFrame(ms(n),encodeManifest(new Map(on?[['video',meta]]:[])));g.finish();await until(()=>w.dec.applied(gen.epoch)===BigInt(n),'snapshot')};
 try{
  await snapshot(true);
  for(let i=0;i<6;i++){await snapshot(false);await snapshot(true)}
  assert.equal(w.events.filter(e=>e.kind==='track_reopened').length,6);
  raw.close();await until(()=>w.events.some(e=>e.kind==='instance_ended'),'session ended');
  await until(()=>w.events.filter(e=>e.kind==='accepted').length===2,'same epoch accepted again',8000);
  await snapshot(true);await snapshot(false);await snapshot(true);
  assert.equal(w.events.filter(e=>e.kind==='track_reopened').length,6);
  assert.ok(w.events.some(e=>e.kind==='track_refused'&&e.reason==='reopen_rate'));
  console.log('P2 second session accepted; seventh park/reopen refused; six reopen events total');
 }finally{await w.dec.close();bc.close();route.withdraw()}
},15000);

test('P3 policy ownership remains exclusive after bridge close',async()=>{
 const w=await world({tracks:{}});const policy=w.dec.policy;await w.dec.close();
 assert.throws(()=>new DecryptBridge({policy,credential:w.c,local:new Origin.Producer(),localPath:Path.from('new'),connect:async()=>undefined}),/already owned/);
 console.log('P3 closed policy cannot be rebound to a new bridge');
});


test('P4 held manifest coalesces track removal into the latest atomic snapshot',async()=>{
 const w=await world({tracks:{video:1000,audio:1000}}),generation=w.c.produce();let tick:(()=>void)|undefined;
 const b=new EncryptBridge({local:w.pubLocal,localPath:Path.from('local/cam'),relay:w.relay,path:w.abs(generation.epoch),generation,timers:{set(fn){tick=fn;return fn},clear(){}}});
 await b.start();await until(()=>b.snapshot.size===2,'both listed');await sleep(30);w.dec.announce(w.rel(generation.epoch));
 await until(()=>w.events.some(e=>e.kind==='manifest_applied'&&e.names.length===2),'initial snapshot');
 const subtle=crypto.subtle as any,original=subtle.encrypt;let release!:()=>void;const gate=new Promise<void>(r=>release=r);let seals=0;
 subtle.encrypt=async(...a:any[])=>{seals++;await gate;return original.apply(subtle,a)};
 try{
  tick!();await until(()=>seals===1,'held refresh');
  w.plain.broadcast.removeTrack('video');await until(()=>!b.snapshot.has('video'),'removal observed');
  for(let i=0;i<200;i++)tick!();release();
  await until(()=>w.events.some(e=>e.kind==='manifest_applied'&&e.names.length===1&&e.names[0]==='audio'),'latest atomic snapshot');
  await sleep(30);assert.equal(seals,2);console.log('P4 two seals: in-flight snapshot then latest audio-only snapshot');
 }finally{release();subtle.encrypt=original;await b.retire();await w.dec.close()}
});
