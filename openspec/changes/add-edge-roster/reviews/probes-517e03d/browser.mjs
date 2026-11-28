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
 const h={calls:[],pcs:[],timers:[],streams:[]};
 h.room=createRoom({origin:'http://127.0.0.1:1', now:()=>1700000000000,
 schedule(fn,ms){const t={fn,ms};h.timers.push(t);return t},clear(t){t.cleared=true},
 fetch: async(url,init)=>{
  h.calls.push({url,init});
  if(url.endsWith('/roster')){ let controller;const body=new ReadableStream({start(c){controller=c}});h.streams.push({controller,signal:init.signal});return new Response(body,{headers:{'content-type':'text/event-stream','cache-control':'no-store'}}); }
  if(url.endsWith('/admit')) {const intent=JSON.parse(init.body);if(options.admit) await options.admit(intent);return new Response(JSON.stringify({...intent,root,exp:1700000060}),{headers:{'cache-control':'no-store'}})}
  if(init.method==='DELETE')return new Response(null,{status:204});
  return new Response('v=0\r\n',{status:201,headers:{location:`/session/s${h.calls.length}`}})
 },getUserMedia:async()=>({getTracks:()=>[{stop(){}}]}),
 createPeerConnection(){ const pc={closed:false,connectionState:'new',listeners:[],addTrack(){},addTransceiver(){},addEventListener(t,f){this.listeners.push(f)},removeEventListener(){},async createOffer(){return {type:'offer',sdp:'v=0'}},async setLocalDescription(d){this.localDescription=d},async setRemoteDescription(){this.connectionState='connected'},close(){this.closed=true}};h.pcs.push(pc);return pc; }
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
