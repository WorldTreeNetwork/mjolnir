import fs from 'node:fs';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {pathToFileURL} from 'node:url';
import {createHash} from 'node:crypto';
const root=process.cwd();
const inputs=JSON.parse(fs.readFileSync('openspec/changes/add-call-e2ee/reviews/2026-12-06-c3-309f41e5-evidence/inputs.json'));
process.env.MOQ_ROOT=inputs.MOQ_ROOT;
const scratch=inputs.MOQ_ROOT.replace(/moqws\/moq$/, '');
const acorn=createRequire(inputs.MOQ_ROOT+'/package.json')('acorn');
let fixture=fs.readFileSync('clients/call-crypto/page/closure.test.mjs','utf8').split('test("positive:')[0].replace('"./closure.mjs"',JSON.stringify(pathToFileURL(root+'/clients/call-crypto/page/closure.mjs').href));
fixture+=`
for(const [label,body] of [
 ['control','async e=>(await o.audioWorklet.addModule(e),!0)'],
 ['var initializer','async e=>{var e="/unmanifested/extensionless";await o.audioWorklet.addModule(e)}'],
 ['for-of write','async e=>{for(e of ["/unmanifested/extensionless"]){await o.audioWorklet.addModule(e)}}'],
 ['generator callback','async function*(e){await o.audioWorklet.addModule(e)}']
]){const f=fixture(); const s=f.files.get('app-2.js').toString(); const from='async e=>(await o.audioWorklet.addModule(e),!0)';assert.equal(s.split(from).length-1,1);f.files.set('app-2.js',Buffer.from(s.replace(from,body)));console.log('CURRENT CHECKER fixture',label,JSON.stringify(run(f).errors));}
`;
await import('data:text/javascript;base64,'+Buffer.from(fixture).toString('base64'));
for(const label of ['norm','f4']){
 const dir=scratch+label+'/raw'; const name=fs.readdirSync(dir).find(n=>/^app-.*\.js$/.test(n)); const src=fs.readFileSync(dir+'/'+name,'utf8');
 console.log('INPUT',label,name,createHash('sha256').update(src).digest('hex'));
 if(label!=='norm')continue;
 const ast=acorn.parse(src,{ecmaVersion:'latest',sourceType:'module'});
 for(const st of ast.body)if(st.type==='VariableDeclaration')for(const d of st.declarations)if(['AA','$M','BP'].includes(d.id.name)){
 const f=d.init;assert.equal(f.type,'ArrowFunctionExpression');assert.equal(f.async,true);assert.equal(f.params.length,0);assert.equal(f.body.type,'TemplateLiteral');assert.equal(f.body.expressions.length,0);
 const fn=Function('return ('+src.slice(f.start,f.end)+')')();
 console.log('EXTRACTED constant',d.id.name,await fn(undefined),await fn({pathname:'/unmanifested/'}));
 }
 const anchor='AA(TA.url).then(async e=>(await o.audioWorklet.addModule(e),!0))';assert.equal(src.split(anchor).length-1,1);
 for(const [label,callback] of [
 ['control','async e=>(await o.audioWorklet.addModule(e),!0)'],
 ['var initializer','async e=>{var e="/unmanifested/extensionless";await o.audioWorklet.addModule(e)}'],
 ['for-of write','async e=>{for(e of ["/unmanifested/extensionless"]){await o.audioWorklet.addModule(e)}}'],
 ['generator callback','async function*(e){await o.audioWorklet.addModule(e)}']]){
 acorn.parse(src.replace(anchor,'AA(TA.url).then('+callback+')'),{ecmaVersion:'latest',sourceType:'module'});
 const targets=[];const o={audioWorklet:{addModule:async u=>targets.push(u)}};
 const cb=Function('o','return ('+callback+')')(o);
 await Promise.resolve('/call/assets/__MJOLNIR_BUILD_ID__/capture-worklet.js').then(cb);
 console.log('NORMALIZED real-site replacement, extracted callback execution',label,JSON.stringify(targets));
 }
 for(const name of ['capture-worker.js','capture-worklet.js','render-worklet.js']){
 const a=fs.readFileSync(dir+'/assets/'+name),b=fs.readFileSync(scratch+'f4/raw/assets/'+name);assert.deepEqual(a,b);console.log('HOSTED equal',name,createHash('sha256').update(a).digest('hex'));
 }
}
console.log('No finalizer, producer, stage, build or browser run. Current checker fixture != proposed checker. Callback execution uses a recording stub.');
