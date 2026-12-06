// Finite review probes. No browser, networking, source mutation or real media.
// Run from the repository root: node <this-file>
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import assert from "node:assert/strict";
import { spawnSync, execFileSync } from "node:child_process";
import { stripTypeScriptTypes } from "node:module";
const root = process.cwd();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "c3-client-review-"));
try {
  // Reuse only maintained fake port helpers; execute the unchanged production core.
  let helpers = fs.readFileSync("clients/call-crypto/call/session.test.ts", "utf8").split('// ---- Lifetime ----')[0];
  helpers = helpers.replace(/from "\.\/(.*?)"/g, (_, p) => `from "${root}/clients/call-crypto/call/${p}"`);
  const probe = helpers + `
async function supersededRig() {
 const h = harness(); await joined(h);
 const self = new FakeReader(); selfReader(h)[0].d.resolve(self); await tick();
 self.emit({playback:true, superseded:true}); await tick();
 assert.equal(h.session.superseded,true); assert.equal(h.session.publishing,false);
 return h;
}
{
 const h = await supersededRig();
 const pending = h.session.resume(); await tick();
 h.publishers[1].reject(new Error("setup failed"));
 assert.equal(await pending,false);
 const retry = await h.session.resume();
 assert.equal(retry,false); assert.equal(h.publishers.length,2);
 assert.equal(h.session.superseded,false); assert.equal(h.session.publishing,false);
 console.log("R2 resume rejection: superseded=false, publishing=false; retry=false, no new factory");
 await h.session.leave();
}
{
 const h = await supersededRig();
 const pending = h.session.reconnect(); await tick();
 h.dials[1].d.resolve(new FakeTransport()); assert.equal(await pending,true);
 assert.equal(h.session.superseded,true); assert.equal(h.session.publishing,false);
 assert.equal(h.states.at(-1),"connected");
 // Exact app.ts visibility predicate, without a DOM/browser harness.
 const hidden = h.states.at(-1) !== "superseded_by_another_instance";
 assert.equal(hidden,true);
 console.log("R2 reconnect after supersession: superseded=true, publishing=false, state=connected; app predicate hides resume");
 await h.session.leave();
}
`;
  const file = path.join(tmp,"core.ts"); fs.writeFileSync(file,probe);
  const r=spawnSync(process.execPath,[file],{encoding:"utf8",timeout:10000});
  process.stdout.write(r.stdout); process.stderr.write(r.stderr);
  assert.equal(r.status,0);
  // Extract the actual pinned synchronous worklet setup, stopping at spawn. The fake effect
  // deliberately records but does not execute the async worklet load. This proves construction,
  // not actual browser playback or a thrown AudioWorkletNode error.
  const git=process.env.MOQ_GIT ?? path.join(os.homedir(),".cargo/git/checkouts/moq-71b39088639cef96/4a6f522");
  const pin="4a6f522483168ace392718d68b58a402533c897d";
  const src=execFileSync("git",["-C",git,"show",`${pin}:js/watch/src/audio/decoder.ts`],{encoding:"utf8"});
  const prefix=src.slice(src.indexOf("#runWorklet(effect: Effect): void {"),src.indexOf("\n\t\teffect.spawn(async () => {",src.indexOf("#runWorklet(effect: Effect): void {")));
  const code=stripTypeScriptTypes(`class Probe { ${prefix.replaceAll("#","")} effect.spawn(() => {}); } }`,{mode:"strip"});
  let contexts=0,spawns=0;
  const Probe=Function("AudioContext",code+"; return Probe;")(class { constructor(){ contexts++; } close(){} });
  const p=new Probe();
  p.shape={sampleRate:48000,channels:2}; p.source={in:{broadcast:{in:{enabled:true}}}};
  p.sync={out:{buffered:{}}}; p.out={sampleRate:{},context:{}};p.in={enabled:false};
  p.runWorklet({get:x=>x,set:()=>{},cleanup:()=>{},spawn:()=>{spawns++;}});
  assert.equal(contexts,1);assert.equal(spawns,1);
  console.log("R4 pinned decoder prefix: enabled=false still constructs 1 AudioContext and schedules 1 worklet task (catalog shape present)");
} finally { fs.rmSync(tmp,{recursive:true,force:true}); }
