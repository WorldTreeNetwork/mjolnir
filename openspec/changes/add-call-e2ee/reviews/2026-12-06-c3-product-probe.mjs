import fs from 'node:fs';
import {stripTypeScriptTypes} from 'node:module';
import {pathToFileURL} from 'node:url';
import assert from 'node:assert/strict';
const base=process.cwd()+'/clients/call-crypto/';
const media=await import(pathToFileURL(base+'call/media-state.ts'));
const codec=await import(pathToFileURL(base+'call/codec-policy.ts'));
let source=fs.readFileSync(base+'page/call-session.ts','utf8').replace(/^import .*;\n/gm,'').replace('export class CallSession','class CallSession').replaceAll('import.meta.url',JSON.stringify(pathToFileURL(base+'page/call-session.ts').href));
source=stripTypeScriptTypes(source);
const pending=()=>{let resolve;const promise=new Promise(r=>resolve=r);return {promise,resolve};};
const noop=()=>{};
let dial, mic, audioAllocated=0;
const signal={subscribe:()=>noop};
class Producer {consume(){return this;} announced(){return {next:()=>new Promise(noop)}}}
class Capture {close(){}}
class AudioEncoder {constructor(){audioAllocated++;this.out={catalog:signal}}close(){}}
const Publish={assets:noop,Broadcast:class{close(){}},Video:{Capture,Encoder:class{}},Audio:{Capture,Encoder:AudioEncoder}};
class Credential {async path(){return 'opaque'} produce(){return {epoch:'epoch'}}}
class EncryptBridge {async start(){} async retire(){}}
Object.defineProperty(globalThis,'navigator',{value:{mediaDevices:{getUserMedia:()=>mic.promise}},configurable:true});
globalThis.isSecureContext=true;
globalThis.WebTransport=function(){};globalThis.AudioEncoder=function(){};globalThis.AudioWorkletNode=function(){};
const imports={Connection:{connect:()=>dial.promise},Origin:{Producer},Path:{from:x=>x},Credential,Publish,Watch:{assets:noop},DecryptBridge:class{},EncryptBridge,followConnector:noop,InstancePolicy:class{},Admission:class{},contextFor:()=>'',...codec,...media,admissionUrl:()=> 'https://example.invalid/',redact:()=> 'redacted'};
const CallSession=new Function(...Object.keys(imports),source+'\nreturn CallSession;')(...Object.values(imports));
function setup(){const states=[]; const s=new CallSession({label:'a',owner:'o',room:'r',kid:1,secret:{},removedLabels:[],relays:['https://example.invalid'],admission:{token:'synthetic'}},{state:x=>states.push(x),video:noop,audio:noop,peers:noop,remoteCanvas:noop});return {s,states}}
function transport(){const closed=pending();let closes=0;return {closed:closed.promise,close(){closes++;closed.resolve()},get closes(){return closes}}}
{
 dial=pending();const {s,states}=setup();const joining=s.connect();await s.leave();const t=transport();dial.resolve(t);await joining;
 assert.equal(t.closes,0);assert.equal(states.at(-1),'connected');
 console.log('REPRO late connection after leave: connected emitted, late transport close count=0');
}
{
 mic=pending();const {s}=setup();const starting=s.startPublishing();await new Promise(r=>setImmediate(r));await s.leave();let stopped=0;const before=audioAllocated;mic.resolve({getAudioTracks:()=>[{stop(){stopped++}}]});await starting;
 assert.equal(audioAllocated,before+1);assert.equal(stopped,0);
 console.log('REPRO microphone capture after leave: audio encoder constructed, late track stop count=0');
}
{
 dial=pending();const {s,states}=setup();const a=transport();const first=s.connect();dial.resolve(a);await first;dial=pending();const replacement=s.reconnect();const b=transport();dial.resolve(b);await replacement;await Promise.resolve();
 assert.equal(states.at(-1),'reconnect_failed');assert.equal(b.closes,0);await s.leave();
 console.log('REPRO successful reconnect: closing old transport emits reconnect_failed while replacement remains open');
}
{
 const caps=codec.capabilities({isSecureContext:true,AudioEncoder:function(){},AudioWorkletNode:function(){},getUserMedia:function(){}});
 assert.equal(caps.audioPublish,true);assert.equal(caps.audioWatch,false);
 console.log('REPRO missing AudioDecoder: audioPublish gate=true (required all-audio capability gate absent)');
}
