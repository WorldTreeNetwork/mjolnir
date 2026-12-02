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

for (const invited of [false,true]) test(`current pre-ICE retry accepted, detached/old callbacks rejected: invited=${invited}`,async()=>{
 const h=harness({pc:(pc,n)=>{if(n===3)pc.setRemoteDescription=async()=>{pc.connectionState='connecting';pc.ontrack({track:{id:'pre-ICE'}})}}});
 await h.room.join({...mint,peerPaths:invited?['bob/cam']:[]});
 if(!invited){h.send(event('snapshot',['bob/cam']));await tick()}
 const old=h.pcs[1];old.connectionState='disconnected';for(const f of old.listeners)f();
 old.ontrack({track:{id:'detached'}});assert.equal(h.remoteTracks.length,0);
 h.timers.find(t=>t.ms===1000&&!t.cleared).fn();await tick();
 const current=h.pcs[2];assert.equal(current.connectionState,'connecting');
 assert.deepEqual(h.remoteTracks.map(a=>a[2].track.id),['pre-ICE']);
 old.ontrack({track:{id:'old-before-ICE'}});assert.equal(h.remoteTracks.length,1);
 current.connectionState='connected';for(const f of current.listeners)f();await tick();
 current.ontrack({track:{id:'current'}});old.ontrack({track:{id:'old-after-ICE'}});
 assert.deepEqual(h.remoteTracks.map(a=>a[2].track.id),['pre-ICE','current']);
 await h.room.teardown();current.ontrack({track:{id:'retired-generation'}});assert.equal(h.remoteTracks.length,2);
});
for(const reset of [false,true])test(`new lease with attempt counter reset safe: reset=${reset}`,async()=>{
 const h=harness();await h.room.join(mint);h.send(event('snapshot',['bob/cam']));await tick();
 const old=h.pcs[1];assert.equal(h.room.status().peers['bob/cam'].attempt,1);
 if(reset){h.send(event('reset',{}));await tick();h.timers.find(t=>t.ms===200&&!t.cleared).fn();await tick();h.send(event('snapshot',['bob/cam']),1)}
 else h.send(event('absent','bob/cam')+event('present','bob/cam'));
 await tick();assert.equal(h.room.status().peers['bob/cam'].attempt,1);
 const current=h.pcs[2];current.ontrack({track:{id:'current'}});old.ontrack({track:{id:'old'}});
 assert.deepEqual(h.remoteTracks.map(a=>a[2].track.id),['current']);await h.room.teardown();
});
