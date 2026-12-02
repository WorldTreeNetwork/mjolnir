// Independent exact-52620b58 probe: retirement must join held detached copies.
import {test} from 'bun:test';
import assert from 'node:assert/strict';
import {Origin,Path,Time} from '../../../../clients/call-crypto/node_modules/@moq/net/src/index.ts';
import {Broadcast} from '../../../../clients/call-crypto/node_modules/@moq/e2ee/src/index.ts';
import {DecryptBridge,EncryptBridge} from '../../../../clients/call-crypto/bridge.ts';
import {encodeManifest} from '../../../../clients/call-crypto/manifest.ts';
import {world,enc,ms,sleep,until} from '../../../../clients/call-crypto/pinned-support.ts';
const bound=(t:any,k:PropertyKey)=>{const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v};
const meta={timescale:1000,maxAgeMs:null,priority:0};

test('R5 retirement waits for actual held writes from detached pumps',async()=>{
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
  assert.deepEqual(b.load,{names:1,copies:32,active:0,tasks:35});
  assert.equal(seals,2);
  let settled=false;const retiring=b.retire().then(v=>{settled=true;return v});
  await sleep(40);assert.equal(settled,false,'retirement must wait for held pinned writes');
  assert.equal(b.load.copies,32,'abort must not return charged permits early');
  release();assert.equal(await retiring,true);
  assert.equal(seals,2,'queued replaced writes and pending manifest never seal after retire');
  assert.equal(b.load.tasks,0);assert.equal(b.load.copies,0);
  console.log('R5: 32 detached copies charged while retire waits; release joins to 0 tasks/copies; seals remain 2');
 }finally{const retired=b.retire();release();subtle.encrypt=original;assert.equal(await retired,true);await w.dec.close()}
});

