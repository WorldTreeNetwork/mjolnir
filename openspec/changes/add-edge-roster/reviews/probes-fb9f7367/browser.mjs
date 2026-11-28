// Run: ROOM_SOURCE=/absolute/exact-export/native/mjolnir_room/src/room.js node --test browser.mjs
import assert from 'node:assert/strict';
import test from 'node:test';
import { pathToFileURL } from 'node:url';
const {createRoom, createRosterParser, consumeRoster} = await import(pathToFileURL(process.env.ROOM_SOURCE).href);
const tick = () => new Promise(r=>setImmediate(r));
const root = `t/${'1'.repeat(32)}/~open/r1`;
const event = (name,data) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`;
const mint = {token:'review',root,expectedRoot:root,kind:'open',selfPath:'alice/cam',peerPaths:[],retryMs:1000};
function harness(options={}) {
 const h={calls:[],pcs:[],timers:[],streams:[],remoteTracks:[]};
 h.room=createRoom({origin:'http://127.0.0.1:1', onRemoteTrack:(...args)=>h.remoteTracks.push(args), now:()=>1700000000000,
 schedule(fn,ms){const t={fn,ms};h.timers.push(t);return t},clear(t){t.cleared=true},
 fetch: async(url,init)=>{
  h.calls.push({url,init});
  if(url.endsWith('/roster')){ let controller;const body=new ReadableStream({start(c){controller=c}});h.streams.push({controller,signal:init.signal});return new Response(body,{headers:{'content-type':'text/event-stream','cache-control':'no-store'}}); }
  if(url.endsWith('/admit')) {const intent=JSON.parse(init.body);if(options.admit) await options.admit(intent);return new Response(JSON.stringify({...intent,root,exp:1700000060}),{headers:{'cache-control':'no-store'}})}
  if(options.media) await options.media(url,init);
  if(init.method==='DELETE')return new Response(null,{status:204});
  return new Response('v=0\r\n',{status:201,headers:{location:`/session/s${h.calls.length}`}})
 },getUserMedia:async()=>({getTracks:()=>[{stop(){}}]}),
 createPeerConnection(){ const pc={closed:false,connectionState:'new',listeners:[],addTrack(){},addTransceiver(){},addEventListener(t,f){this.listeners.push(f)},removeEventListener(){},async createOffer(){return {type:'offer',sdp:'v=0'}},async setLocalDescription(d){this.localDescription=d},async setRemoteDescription(){this.connectionState='connected'},close(){this.closed=true}};h.pcs.push(pc); if(options.pc) options.pc(pc,h.pcs.length);return pc; }
 });
 h.send=(text,index=0)=>h.streams[index].controller.enqueue(new TextEncoder().encode(text));
 return h;
}
test('CRLF snapshot is consumed incrementally',()=>{const p=createRosterParser();for(const c of event('snapshot',['bob/cam']).replaceAll('\n','\r\n'))consumeRoster(p,c);assert.equal(p.snapshot,true);assert.deepEqual(p.members,['bob/cam'])});
test('standalone heartbeat does not invalidate authority',()=>{const p=createRosterParser();consumeRoster(p,event('snapshot',[]));consumeRoster(p,': heartbeat\n\n');assert.equal(p.invalid,false)});
test('overlength path rejected',()=>{const p=createRosterParser();consumeRoster(p,event('snapshot',['x'.repeat(4097)]));assert.equal(p.invalid,true)});
test('C1 control rejected',()=>{const p=createRosterParser();consumeRoster(p,event('snapshot',['bob/\u0085cam']));assert.equal(p.invalid,true)});
test('snapshot member admitted and played',async()=>{const h=harness();await h.room.join(mint);h.send(event('snapshot',['bob/cam']));await tick();assert.equal(h.calls.filter(c=>c.url.endsWith('/admit')&&JSON.parse(c.init.body).broadcast==='bob/cam').length,1);assert.equal(h.pcs.length,2)});
test('live present admission creates a peer',async()=>{const h=harness();await h.room.join(mint);h.send(event('snapshot',[])+event('present','bob/cam'));await tick();assert.equal(h.calls.filter(c=>c.url.endsWith('/admit')&&JSON.parse(c.init.body).broadcast==='bob/cam').length,1);assert.equal(h.pcs.length,2);assert.equal(h.room.status().peers['bob/cam'].failed,false)});
test('reset aborts old response before retry',async()=>{const h=harness();await h.room.join(mint);h.send(event('snapshot',[])+event('reset',{}));await tick();assert.equal(h.streams[0].signal.aborted,true)});
test('EOF progresses while per-peer admission is pending',async()=>{let release;const wait=new Promise(r=>release=r);const h=harness({admit:i=>i.operation==='subscribe'?wait:undefined});await h.room.join(mint);h.send(event('snapshot',[])+event('present','bob/cam'));await tick();h.streams[0].controller.close();await tick();const retry=h.timers.find(t=>t.ms===200);release();await tick();assert.ok(retry,'EOF must invalidate without waiting for the admission request')});
test('invitation-owned peer survives roster reset',async()=>{const h=harness();await h.room.join({...mint,peerPaths:['bob/cam']});h.send(event('snapshot',[])+event('reset',{}));await tick();assert.equal(h.pcs[1].closed,false)});

test('absent during held offer must prevent subsequent media POST',async()=>{
 let release; const wait=new Promise(r=>release=r);
 const h=harness({pc:(pc,n)=>{if(n===2)pc.createOffer=async()=>{await wait;return {type:'offer',sdp:'v=0'}}}});
 await h.room.join(mint); h.send(event('snapshot',['bob/cam'])); await tick();
 h.send(event('absent','bob/cam')); await tick(); release(); await tick(); await tick();
 assert.equal(h.calls.filter(c=>c.url.includes('/whep')).length,0,'retired peer posted SDP after absent');
 assert.equal(h.pcs[1].closed,true,'retired negotiating PC leaked');
});
test('reset immediately retires held negotiation before retry timer fires',async()=>{
 let release; const wait=new Promise(r=>release=r);
 const h=harness({pc:(pc,n)=>{if(n===2)pc.createOffer=async()=>{await wait;return {type:'offer',sdp:'v=0'}}}});
 await h.room.join(mint); h.send(event('snapshot',['bob/cam'])); await tick();
 h.send(event('reset',{})); await tick(); release(); await tick(); await tick();
 assert.equal(h.calls.filter(c=>c.url.includes('/whep')).length,0,'invalidated roster still posted SDP');
});
test('same-path replacement cannot adopt retired admission',async()=>{
 const releases=[];const h=harness({admit:i=>i.operation==='subscribe'?new Promise(r=>releases.push(r)):undefined});
 await h.room.join(mint);h.send(event('snapshot',['bob/cam']));await tick();
 h.send(event('absent','bob/cam')+event('present','bob/cam'));await tick();
 assert.equal(releases.length,2);releases[0]();await tick();
 assert.equal(h.pcs.length,1,'old admission created replacement PC before new admission resolved');
 releases[1]();await tick();
});
test('old track callback cannot target same-path replacement attempt',async()=>{
 const h=harness();let tracks=0;
 // Install a receiver through a new harness hook below.
 await h.room.join(mint);h.send(event('snapshot',['bob/cam']));await tick();
 const old=h.pcs[1];h.send(event('absent','bob/cam')+event('present','bob/cam'));await tick();
 old.ontrack({track:{kind:'video'}});
 assert.equal(h.remoteTracks.length,0,'old PC delivered track into replacement tile');
});
test('UTF8 byte bound rejects a multibyte suffix above 4096 bytes',()=>{
 const p=createRosterParser();consumeRoster(p,event('snapshot',['é'.repeat(2100)]));assert.equal(p.invalid,true);
});
test('snapshot JSON cap is independent of parser framing allowance',()=>{
 const p=createRosterParser();consumeRoster(p,'event: snapshot\ndata: '+ ' '.repeat(524287)+'[]\n\n');assert.equal(p.invalid,true);
});
test('delta JSON cap is independent of parser framing allowance',()=>{
 const p=createRosterParser();consumeRoster(p,event('snapshot',[]));consumeRoster(p,'event: present\ndata: '+ ' '.repeat(8194)+'"bob/cam"\n\n');assert.equal(p.invalid,true);
});
test('malformed order, shape, duplicate snapshot and duplicate members invalidate',()=>{
 for(const input of [event('present','bob/cam'),event('snapshot',{}) ,event('snapshot',['bob/cam','bob/cam']),event('snapshot',[])+event('snapshot',[]),event('unknown',{}),'event: snapshot\ndata: [\n\n']) {
  const p=createRosterParser();consumeRoster(p,input);assert.equal(p.invalid,true,input);
 }
});
test('EOF during incomplete UTF8 invalidates and aborts',async()=>{
 const h=harness();await h.room.join(mint);h.send(event('snapshot',[]));await tick();
 h.streams[0].controller.enqueue(Uint8Array.from([0xc3]));h.streams[0].controller.close();await tick();
 assert.equal(h.streams[0].signal.aborted,true);assert.ok(h.timers.some(t=>t.ms===200));
});

test('old PC track callback cannot target a retry within the same path lease',async()=>{
 const h=harness();await h.room.join(mint);h.send(event('snapshot',['bob/cam']));await tick();
 const old=h.pcs[1];old.connectionState='disconnected';for(const f of old.listeners)f();
 const retry=h.timers.find(t=>t.ms===1000&&!t.cleared);assert.ok(retry);retry.fn();await tick();
 assert.equal(h.pcs.length,3);assert.equal(h.room.status().peers['bob/cam'].attempt,2);
 h.pcs[2].ontrack({track:{kind:'video',id:'new'}});assert.equal(h.remoteTracks.length,1);
 old.ontrack({track:{kind:'video',id:'old'}});
 assert.equal(h.remoteTracks.length,1,'closed old PC emitted a stale track into replacement attempt');
});
test('full-root exact UTF8 byte and depth bounds, atomic snapshot validation',()=>{
 for(const [suffix,valid] of [['x'.repeat(4096-new TextEncoder().encode(root+'/').length),true],['x'.repeat(4097-new TextEncoder().encode(root+'/').length),false],[Array(28).fill('x').join('/'),true],[Array(29).fill('x').join('/'),false]]) {
  const p=createRosterParser(root);consumeRoster(p,event('snapshot',['bob/cam',suffix]));assert.equal(p.invalid,!valid);
  if(!valid)assert.deepEqual(p.members,[]);
 }
 for(const [kind,cap,base] of [['snapshot',524288,'[]'],['present',8194,'"bob/cam"']])for(const delta of [0,1]) {
  const p=createRosterParser(root);if(kind==='present')consumeRoster(p,event('snapshot',[]));
  consumeRoster(p,`event: ${kind}\ndata: ${' '.repeat(cap-base.length+delta)}${base}\n\n`);assert.equal(p.invalid,delta===1);
 }
});
test('late answer headers clean only old session, replacement and invited peer survive',async()=>{
 let release;const wait=new Promise(r=>release=r);let posts=0;
 const h=harness({media:(url,init)=>url.includes('/whep')&&++posts===2?wait:undefined});
 await h.room.join({...mint,peerPaths:['invited/cam']});h.send(event('snapshot',['bob/cam']));await tick();
 h.send(event('absent','bob/cam')+event('present','bob/cam'));await tick();
 const replacement=h.pcs[3];assert.equal(replacement.closed,false);release();await tick();await tick();
 assert.equal(h.pcs[1].closed,false);assert.equal(replacement.closed,false);assert.equal(h.room.status().peers['bob/cam'].pc,replacement);
});
test('absence closes a pending PC synchronously and stale answer completion cannot replace the new peer',async()=>{
 let release;const wait=new Promise(r=>release=r);
 const h=harness({pc:(pc,n)=>{if(n===2)pc.setRemoteDescription=async()=>{await wait;pc.connectionState='connected'}}});
 await h.room.join(mint);h.send(event('snapshot',['bob/cam']));await tick();
 const old=h.pcs[1];h.send(event('absent','bob/cam')+event('present','bob/cam'));await tick();
 assert.equal(old.closed,true);const replacement=h.pcs[2];assert.equal(h.room.status().peers['bob/cam'].pc,replacement);
 release();await tick();assert.equal(replacement.closed,false);assert.equal(h.room.status().peers['bob/cam'].pc,replacement);
 old.connectionState='failed';for(const f of old.listeners)f();await tick();assert.equal(replacement.closed,false);
});

test('stale ICE event after absence cannot install or close replacement peer',async()=>{
 const h=harness({pc:(pc,n)=>{if(n===2)pc.setRemoteDescription=async()=>{pc.connectionState='connecting'}}});
 await h.room.join(mint);h.send(event('snapshot',['bob/cam']));await tick();const old=h.pcs[1];
 h.send(event('absent','bob/cam')+event('present','bob/cam'));await tick();assert.equal(old.closed,true);
 const replacement=h.pcs[2];old.connectionState='connected';for(const f of old.listeners)f();await tick();
 assert.equal(replacement.closed,false);assert.equal(h.room.status().peers['bob/cam'].pc,replacement);
});
