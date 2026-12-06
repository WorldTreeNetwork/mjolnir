// Independent finite review probes. Run from repository root with node.
// Source evaluated with dependency seams only; no browser, network, build, or production edits.
import fs from 'node:fs';
import assert from 'node:assert/strict';
import { stripTypeScriptTypes } from 'node:module';
import { pathToFileURL } from 'node:url';
const base = process.cwd() + '/clients/call-crypto/';
const {CallSession: Core} = await import(pathToFileURL(base+'call/session.ts'));
const {Lifetime} = await import(pathToFileURL(base+'call/lifetime.ts'));
const codec = await import(pathToFileURL(base+'call/codec-policy.ts'));
const strip = s => stripTypeScriptTypes(s.replace(/^import .*;\n/gm,''));
const harnessSource = fs.readFileSync(base+'call/session.test.ts','utf8').split('// ---- Lifetime ----')[0];
const makeHarness = C => new Function('CallSession','Lifetime','assert',strip(harnessSource)+'\nreturn {harness,joined,FakeTransport,FakeReader,tick};')(C,Lifetime,assert);
const {harness,joined,FakeTransport,tick} = makeHarness(Core);
const pending = () => {let resolve,reject; const promise=new Promise((a,b)=>{resolve=a;reject=b});return {promise,resolve,reject};};
const noop=()=>{};

// The dial's own fence runs, then leave wins before the caller resumes from await #dial().
{
 const h=harness(); const joining=h.session.join(); const t=new FakeTransport();
 h.dials[0].d.resolve(t); queueMicrotask(()=>void h.session.leave()); await tick();
 assert.equal(h.session.closed,true); assert.equal(h.publishers.length,1);
 assert.equal(h.streams.size,1); assert.equal(t.closes,1);
 h.publishers[0].resolve(h.publisher()); await joining;
 console.log('REPRO R1: leave between dial and install still starts announcement feed and publisher');
}
{
 const h=harness(); await joined(h); const rc=h.session.reconnect();
 h.dials[1].d.resolve(new FakeTransport()); queueMicrotask(()=>void h.session.leave());
 assert.equal(await rc,true); assert.equal(h.session.closed,true);
 console.log('REPRO R1/R3: reconnect resolves true after leave wins the post-dial boundary');
}
{
 const h=harness(); const a=h.session.join(); h.dials[0].d.resolve(new FakeTransport()); await tick();
 let done=false; const b=h.session.join().then(()=>{done=true}); await tick();
 assert.equal(done,true); assert.equal(h.publishers.length,1);
 await h.session.leave(); h.publishers[0].resolve(h.publisher()); await a; await b;
 console.log('REPRO coalescing: second join resolves before the first publisher/capture setup finishes');
}

// Compare the two plausible meanings of the unpreserved late-publisher mutant.
for (const mode of ['drop-return-only','drop-adoption']) {
 let source=fs.readFileSync(base+'call/session.ts','utf8');
 const needle='if (!this.#root.adopt(() => this.#settle(pub.retire()))) return;';
 assert.ok(source.includes(needle));
 source=source.replace(needle,mode==='drop-return-only'?'this.#root.adopt(() => this.#settle(pub.retire()));':'');
 const relay=await import(pathToFileURL(base+'call/relay-config.ts'));
 const media=await import(pathToFileURL(base+'call/media-state.ts'));
 const deps={Lifetime,...relay,...media};
 const C=new Function(...Object.keys(deps),strip(source).replace('export class CallSession','class CallSession')+'\nreturn CallSession;')(...Object.values(deps));
 const h=makeHarness(C).harness(); const j=h.session.join(); h.dials[0].d.resolve(new FakeTransport()); await tick(); await h.session.leave();
 const pub=h.publisher(); h.publishers[0].resolve(pub); await j;
 assert.equal(pub.retired,mode==='drop-return-only'?1:0);
 console.log(`MUTANT ${mode}: retired=${pub.retired}; captures=${h.acquires.length}`);
}

// Evaluate actual adapter factories; the substituted Core exposes ports without changing them.
let ports;
const state={paths:[],broadcasts:[],bridges:[],players:[],captures:[],intervals:new Set(),events:[],start:undefined,throwEncoder:false,throwPlayer:false};
class Producer {consume(){return this} close(){} }
class Capture {constructor(){this.closed=false;state.captures.push(this)} close(){this.closed=true}}
class Encoder {constructor(){if(state.throwEncoder)throw Error('synthetic encoder failure');this.out={catalog:{subscribe:()=>noop},error:{subscribe:()=>noop}}} close(){}}
class Credential {path(){const d=pending();state.paths.push(d);return d.promise} produce(){return {epoch:'synthetic'}}}
class EncryptBridge {constructor(o){this.o=o;this.retired=false;state.bridges.push(this)} start(){return state.start?.promise??Promise.resolve()} async retire(){this.retired=true}}
class DecryptBridge {constructor(){this.closed=false;state.bridges.push(this)} async close(){this.closed=true}}
class Player {constructor(){if(state.throwPlayer)throw Error('synthetic player failure');state.players.push(this)} close(){this.closed=true}}
const Publish={assets:noop,Broadcast:class{constructor(){state.broadcasts.push(this)}close(){this.closed=true}},Video:{Capture,Encoder},Audio:{Capture,Encoder}};
const deps={Core:class{constructor(p,e,x){ports=x}},Connection:{},Origin:{Producer},Path:{from:x=>x},Credential,Publish,Watch:{assets:noop,Player},DecryptBridge,EncryptBridge,followConnector:noop,InstancePolicy:class{},contextFor:()=>'',...codec};
globalThis.document={createElement:()=>({dataset:{}})};
globalThis.window={setInterval:fn=>{state.intervals.add(fn);return fn}};
globalThis.clearInterval=id=>state.intervals.delete(id);
let source=fs.readFileSync(base+'page/call-session.ts','utf8').replaceAll('import.meta.url',JSON.stringify(pathToFileURL(base+'page/call-session.ts').href));
const Adapter=new Function(...Object.keys(deps),strip(source).replace('export class CallSession','class CallSession')+'\nreturn CallSession;')(...Object.values(deps));
new Adapter({label:'me',owner:'owner',room:'room',kid:1,secret:{},removedLabels:[],relays:[],admission:{token:'synthetic'}},{state:c=>state.events.push(c),peers:noop,remoteCanvas:(l,c)=>state.events.push(c?'canvas-added':'canvas-removed')});
{
 const p=ports.publisher(); state.paths.shift().resolve('opaque'); await p;
 state.throwEncoder=true;
 assert.throws(()=>ports.audio({media:{}})); assert.equal(state.captures.at(-1).closed,false);
 assert.throws(()=>ports.video('camera',{media:{}})); assert.equal(state.captures.at(-1).closed,false);
 console.log('REPRO R1 adapter: audio/video encoder construction throws, allocated captures never closed');
}
{
 state.start=pending(); const p=ports.publisher(); state.paths.shift().resolve('opaque'); await tick();
 const bridge=state.bridges.at(-1); assert.equal(bridge.retired,false);
 // The pending factory has provided no retire handle to Core. Its direct callback bypasses Core.
 bridge.o.report({kind:'track_failed'}); assert.equal(state.events.at(-1),'publish_failed');
 state.start.reject(Error('synthetic start rejection')); await assert.rejects(p);
 assert.equal(bridge.retired,false); assert.equal(state.broadcasts.at(-1).closed,true);
 console.log('REPRO R1 adapter: pending/rejected bridge.start has no retire cleanup; direct report bypasses core fence');
}
{
 const p=ports.reader('alice',()=>undefined); state.paths.shift().resolve('opaque'); const r=await p;
 assert.equal(state.events.at(-1),'canvas-added'); assert.equal(state.intervals.size,1);
 await r.close(); assert.equal(state.intervals.size,0);
 console.log('REPRO R1 adapter: reader factory emits canvas and allocates player/interval before late-result adoption can close it');
 state.throwPlayer=true;
 const q=ports.reader('bob',()=>undefined); state.paths.shift().resolve('opaque'); await assert.rejects(q);
 assert.equal(state.bridges.at(-1).closed,false);
 console.log('REPRO R1 adapter: player constructor failure leaves previously allocated DecryptBridge unclosed');
}
