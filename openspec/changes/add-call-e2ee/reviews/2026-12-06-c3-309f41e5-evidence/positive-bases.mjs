import fs from 'node:fs';import path from 'node:path';import {createRequire} from 'node:module';import assert from 'node:assert/strict';import {pathToFileURL} from 'node:url';
const R=process.cwd(),E=R+'/openspec/changes/add-call-e2ee/reviews/2026-12-06-c3-309f41e5-evidence',I=JSON.parse(fs.readFileSync(E+'/inputs.json'));
const {pinnedParsers}=await import(pathToFileURL(R+'/clients/call-crypto/page/closure.mjs'));const {parseJs}=pinnedParsers(createRequire(I.MOQ_ROOT+'/package.json'));
const scratch=path.dirname(path.dirname(I.ARTIFACT_DIR));
for(const [label,dir,bid] of [['raw',scratch+'/f4/raw','0cf22836cd2b89820a5e'],['producer',I.CALL_PAGE_DIR+'/assets/fac33f223f1a29a0e9ba','fac33f223f1a29a0e9ba']]){
 const app=fs.readdirSync(dir).find(n=>/^app-.*\.js$/.test(n)),s=fs.readFileSync(dir+'/'+app,'utf8'),ast=parseJs(s),factories=[];
 const walk=n=>{if(!n||typeof n.type!=='string')return;if(n.type==='VariableDeclarator'&&n.init?.type==='ArrowFunctionExpression'){const v=s.slice(n.init.start,n.init.end);if(/new URL\(`(?:capture-worker|capture-worklet|render-worklet)\.js`/.test(v))factories.push([n.id.name,v]);}for(const v of Object.values(n))if(Array.isArray(v))v.forEach(walk);else if(v&&typeof v==='object')walk(v);};walk(ast);assert.equal(factories.length,3);
 const holder=s.match(/hA=class\{#e;.*?get url\(\)\{return this\.#e\}\}/)[0];
 let init=s.match(/constructor\(e,t\)\{(let n=new URL\(`\.\/`,``\+import.meta.url\);EA\(n\),UN\(n\);)/)[1];init=init.replace('import.meta.url',JSON.stringify('https://same.example/call/assets/'+bid+'/'+app));
 const [capture,render]=Function('const document={baseURI:"https://same.example/call/"};var '+holder+';var TA=new hA,HN=new hA;function EA(e){TA.set(e)}function UN(e){HN.set(e)};'+init+'return [TA.url,HN.url];')();
 console.log(label,app);
 for(const [name,code] of factories){const file=code.match(/new URL\(`([^`]+)`/)[1];const url=await Function('return ('+code+')')()(file==='render-worklet.js'?render:capture);assert.equal(url,'https://same.example/call/assets/'+bid+'/'+file);assert.ok(fs.existsSync(dir+'/'+file)||fs.existsSync(dir+'/assets/'+file));console.log(name,file,url);}
 if(label==='producer'){const m=JSON.parse(fs.readFileSync(I.CALL_PAGE_DIR+'/manifest.json'));for(const file of ['capture-worker.js','capture-worklet.js','render-worklet.js'])assert.ok(m.assets.some(a=>a.name===file));console.log('all targets in producer manifest');}
}
