// Independent review observations of exact 01be6994 + 5ede896c.
// These assert existing defects; repair should invalidate these observations. Bun, local only.
import {test} from 'bun:test';import assert from 'node:assert/strict';
import {Broadcast as NetBroadcast,Time} from '../../../../clients/call-crypto/node_modules/@moq/net/src/index.ts';import {Broadcast,Credential} from '../../../../clients/call-crypto/node_modules/@moq/e2ee/src/index.ts';
import {Duration} from '../../../../clients/call-crypto/node_modules/@moq/clock/src/index.ts';import {ProtectedReader} from '../../../../clients/call-crypto/owned-reader.ts';
import {encodeManifest,parseManifest} from '../../../../clients/call-crypto/manifest.ts';
test('R3 parent reader close does not cancel owned group',async()=>{
 const c=new Credential({context:new TextEncoder().encode('mjolnir-call/v1/test'),kid:1,secret:new Uint8Array(32)});
 const gen=c.produce();const net=new NetBroadcast.Producer();const b=new Broadcast.Producer(net,gen);
 const out=await b.createTrack('video',{timescale:Time.Timescale.MILLI});const g=out.createGroup(10n);
 await g.writeFrame(Time.Timestamp.fromMillis(10),new Uint8Array([1]));
 const r=new ProtectedReader(net.consume(),c.consume(gen.epoch));const t=await r.open('video',{delay:{max:Duration.millis(60000)}});
 const owned=(await t.recvGroup())!;r.close();const f=await owned.read();assert.equal(f?.index,0);assert.equal(t.live.size,1);
 console.log('R3 confirmed: reader.close leaves owned track/group live and exposes buffered plaintext');t.close();b.close();
});
test('R4 valid __proto__ name is silently dropped by encoder',()=>{
 const bytes=encodeManifest(new Map([['__proto__',{timescale:1000,maxAgeMs:null,priority:0}]]));
 assert.equal(new TextDecoder().decode(bytes),'{}');console.log('R4 confirmed: valid __proto__ entry encodes as empty map');
});
import {DecryptBridge} from '../../../../clients/call-crypto/bridge.ts';import {InstancePolicy} from '../../../../clients/call-crypto/reader-policy.ts';import {Origin,Path} from '../../../../clients/call-crypto/node_modules/@moq/net/src/index.ts';
test('R6 timed-out probe keeps pending decrypt and subscriber alive',async()=>{
 const c=new Credential({context:new TextEncoder().encode('mjolnir-call/v1/test'),kid:1,secret:new Uint8Array(32)});const gen=c.produce();const net=new NetBroadcast.Producer();const out=await new Broadcast.Producer(net,gen).createTrack('bridge.tracks',{timescale:Time.Timescale.MILLI});const g=out.createGroup(10n);
 const opaque=String(await c.path('call'));let now=0;let closes=0;let deadline:()=>void;let opens=0;
 const bound=(t:any,k:any)=>{const v=Reflect.get(t,k,t);return typeof v==='function'?v.bind(t):v;};
 const remote=new Proxy(net.consume(),{get(t,k){if(k!=='track')return bound(t,k);return (n:string)=>new Proxy(t.track(n),{get(tt,kk){if(kk!=='subscribe')return bound(tt,kk);return (s:any)=>new Proxy(tt.subscribe(s),{get(st,sk){if(sk!=='close')return bound(st,sk);return (...a:any[])=>{closes++;return st.close(...a);};}});}});}});
 const events:any[]=[];const d=new DecryptBridge({credential:c,policy:new InstancePolicy({profile:'moq-e2ee-01-wip',kid:1,label:'alice',opaque}),local:new Origin.Producer(),localPath:Path.from('mirror'),connect:async()=>remote,now:()=>now,timers:{set(fn,ms){if(ms===1501)deadline=fn;return fn;},clear(){}},report:e=>events.push(e)});
 d.announce(`alice/${opaque}/${gen.epoch}`);await new Promise(r=>setTimeout(r,30));now=1501;deadline!();assert.ok(events.some(e=>e.kind==='probe_timeout'));assert.equal(closes,0);
 const original=crypto.subtle.decrypt.bind(crypto.subtle);crypto.subtle.decrypt=(...a:any[])=>{opens++;return (original as any)(...a);};
 try{await g.writeFrame(Time.Timestamp.fromMillis(10),new TextEncoder().encode('{}'));await new Promise(r=>setTimeout(r,30));assert.equal(opens,1);console.log('R6 confirmed: timeout closes zero subscribers; late frame still invokes decrypt');}finally{crypto.subtle.decrypt=original;d.close();g.finish();net.close();}
});
