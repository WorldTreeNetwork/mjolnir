// Run with bun from repository root after scripts/pinned-deps.sh verify.
import assert from 'node:assert/strict';
const base = process.cwd()+'/clients/call-crypto/';
const {CallSession} = await import(base+'call/session.ts');
const Ann = await import(base+'node_modules/@moq/net/src/announced.ts');
const {WireRoute} = await import(base+'node_modules/@moq/net/src/hop.ts');
const {Path} = await import(base+'node_modules/@moq/net/src/index.ts');
const turn=()=>new Promise(r=>setImmediate(r));
const streams:any[]=[]; const logs:any[]=[]; let input=0;
const caps={transport:true,secure:true,videoPublish:false,audioPublish:false,videoWatch:false,audioWatch:false,screen:false};
const session=new CallSession({label:'me',removedLabels:[],relays:['https://example.invalid'],token:()=> 'synthetic'},
 {state:()=>{},video:()=>{},audio:()=>{}}, {
 caps:()=>caps,timers:{set:()=>0,clear:()=>{}},newInput:()=>++input,closeInput:()=>{},
 dial:async()=>({close(){},closed:new Promise(()=>{})}),
 announcements:()=>{const p=new Ann.Producer();const a=Ann.list(p.consume());streams.push(p);
 return {next:()=>a.next(),synced:()=>a.synced.peek(),onSynced:(fn:any)=>a.synced.subscribe(fn),close:()=>a.close()};},
 reader:async()=>({announce:(p:any)=>logs.push(['announce',p]),withdraw:()=>{},reconcile:(p:any)=>logs.push(['reconcile',p]),close:async()=>{}}),
 publisher:async()=>({retire:async()=>{}}),acquire:async()=>{throw Error('not enabled')},video:()=>{},audio:()=>{},classify:async()=> 'inconclusive',log:()=>{}
 });
await session.join();
const append=(p:any,epoch:string)=>p.append({kind:'start',prefix:Path.from('alice/opaque/'+epoch),captures:undefined,route:WireRoute.default});
append(streams[0],'1');streams[0].synced();await turn();
assert.deepEqual(logs,[['announce','alice/opaque/1'],['reconcile',['alice/opaque/1']]]);
await session.reconnect();logs.length=0;
append(streams[1],'2');append(streams[1],'3');streams[1].synced();await turn();
assert.deepEqual(logs,[['announce','alice/opaque/2'],['announce','alice/opaque/3'],['reconcile',['alice/opaque/2','alice/opaque/3']]]);
await session.leave();
console.log('PASS actual pin Announced.Consumer: sync follows processing final initial event; reconnect reconciles complete new snapshot');
