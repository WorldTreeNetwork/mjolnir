import fs from 'node:fs';
import {execFileSync} from 'node:child_process';
import {pathToFileURL} from 'node:url';
const R=process.cwd(),E=R+'/openspec/changes/add-call-e2ee/reviews/2026-12-06-c3-309f41e5-evidence';
const I=JSON.parse(fs.readFileSync(E+'/inputs.json'));process.env.MOQ_ROOT=I.MOQ_ROOT;
let src=fs.readFileSync(R+'/clients/call-crypto/page/closure.test.mjs','utf8').split('test("positive:')[0].replace('"./closure.mjs"',JSON.stringify(pathToFileURL(R+'/clients/call-crypto/page/closure.mjs').href));
src+=`
for(const [label,from,to] of [
 ['control',INIT,INIT],['plain import.meta.url',INIT,'new URL("./",import.meta.url)'],['suffix empty concat',INIT,'new URL("./",import.meta.url+"")'],['const initializer','let n='+INIT,'const n='+INIT],
 ['alias member mutation','let e=TA.url,t;','let e=TA.url,t;e.pathname="/unmanifested/";'],
 ['shadow setter','let n='+INIT,'const EA=()=>{};let n='+INIT],
 ['generator wrapper','function EA(e)','function* EA(e)'],
 ['URL shadow','let n='+INIT,'const URL=class{constructor(){return new globalThis.URL("https://same.example/unmanifested/")}};let n='+INIT]
]){const f=fixture(),s=f.files.get('app-2.js').toString();if(!s.includes(from))throw Error(label);f.files.set('app-2.js',Buffer.from(s.replace(from,to)));console.log(label,JSON.stringify(run(f).errors));}
`;
await import('data:text/javascript;base64,'+Buffer.from(src).toString('base64'));
let oldProbe=fs.readFileSync(E+'/../2026-12-06-c3-1577fcdf-evidence/base-probe.mjs','utf8');
const oldTest=execFileSync('git',['show','0b5bcb53:clients/call-crypto/page/closure.test.mjs'],{encoding:'utf8'});
oldProbe=oldProbe.replace("fs.readFileSync(root+'/clients/call-crypto/page/closure.test.mjs','utf8')",JSON.stringify(oldTest));
console.log('ORIGINAL PROBE WITH ITS ORIGINAL FIXTURE:');
await import('data:text/javascript;base64,'+Buffer.from(oldProbe).toString('base64'));
