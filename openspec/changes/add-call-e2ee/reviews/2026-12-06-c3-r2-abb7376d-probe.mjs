// Finite fake-port R2 review; run from repository root with node. No source edits.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import assert from "node:assert/strict";
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "r2-recheck-"));
try {
 let helpers = fs.readFileSync("clients/call-crypto/call/session.test.ts", "utf8").split("// ---- Lifetime ----")[0];
 helpers = helpers.replace(/from "\.\/(.*?)"/g, (_, p) => `from "${process.cwd()}/clients/call-crypto/call/${p}"`);
 // Optional immediately ready, contract-following reader exercises the narrow startup boundary.
 helpers = helpers.replace("hooks.reader?.(at);", `hooks.reader?.(at);
 if (immediateReader) { const r = immediateReader; at.own(() => r.close()); return Promise.resolve(r); }`);
 const probe = helpers + `
let immediateReader;
async function rig() {
 const h = harness(); await joined(h);
 const self = new FakeReader(); selfReader(h)[0].d.resolve(self); await tick();
 const stale = self.facts;
 self.emit({playback:true, superseded:true}); await tick();
 return {h, stale};
}
{
 const {h, stale} = await rig();
 const p = h.session.resume(); assert.equal(p,h.session.resume());
 const reconnect = h.session.reconnect(); await tick();
 h.dials[1].d.resolve(new FakeTransport()); assert.equal(await reconnect,true);
 assert.equal(h.session.superseded,true); assert.equal(h.publishers.length,2);
 h.publishers[1].reject(new Error("failed")); assert.equal(await p,false);
 assert.equal(h.session.superseded,true);
 const retry = h.session.resume(); await tick();
 h.publishers[2].resolve(h.publisher("e8")); await tick();
 stale({...FACTS, superseded:true});
 assert.equal(h.session.publishing,true,"old observer is inert");
 for(const a of h.acquires.slice(-2)) a.d.resolve(new FakeTrack());
 assert.equal(await retry,true); assert.equal(h.session.superseded,false);
 assert.equal(h.publishers.length,3); await h.session.leave();
 console.log("PASS concurrent resume coalesces; reconnect preserves retry; failed startup retries; stale old observer inert");
}
{
 const {h} = await rig(); const p=h.session.resume(); await tick();
 const stateCount=h.states.length; await h.session.leave();
 const pub=h.publisher("e8"); h.publishers[1].resolve(pub);
 assert.equal(await p,false); assert.equal(pub.retired,1);
 assert.equal(h.session.publishing,false); assert.equal(h.states.length,stateCount);
 assert.equal(await h.session.resume(),false);
 console.log("PASS Leave during startup retires late publisher; no stale state or restart");
}
{
 const {h} = await rig();
 immediateReader = new FakeReader();
 immediateReader.onFacts = function(fn) { this.facts=fn; fn({...FACTS,superseded:true}); return ()=>{this.facts=undefined;}; };
 const p=h.session.resume(); const pub=h.publisher("e8"); h.publishers[1].resolve(pub);
 assert.equal(await p,false); assert.equal(h.session.superseded,true);
 assert.equal(h.session.publishing,false); assert.equal(pub.retired,1);
 assert.equal(h.acquires.length,2,"no replacement capture before retirement");
 assert.equal(h.publishers.length,2,"no automatic fight");
 immediateReader=undefined;
 const retry=h.session.resume(); await tick(); assert.equal(h.publishers.length,3);
 h.publishers[2].reject(new Error("end")); assert.equal(await retry,false);
 await h.session.leave();
 console.log("PASS immediate authenticated supersession during startup wins before flag clear; explicit retry remains");
}
`;
 const file=path.join(tmp,"probe.ts"); fs.writeFileSync(file,probe);
 const r=spawnSync(process.execPath,[file],{encoding:"utf8",timeout:10000});
 process.stdout.write(r.stdout); process.stderr.write(r.stderr); assert.equal(r.status,0);
} finally { fs.rmSync(tmp,{recursive:true,force:true}); }
