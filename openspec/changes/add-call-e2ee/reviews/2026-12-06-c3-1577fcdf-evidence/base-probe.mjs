// Review-only: use the current positive fixture and preserve all loading-site counts.
import fs from 'node:fs';
import {pathToFileURL} from 'node:url';
const root=process.cwd();
let src=fs.readFileSync(root+'/clients/call-crypto/page/closure.test.mjs','utf8').split('test("positive:')[0];
src=src.replace('"./closure.mjs"',JSON.stringify(pathToFileURL(root+'/clients/call-crypto/page/closure.mjs').href));
src+=`
for (const [label,from,to] of [
 ['control','ctx={url:base}','ctx={url:base}'],
 ['worker base reference substituted','ctx={url:base}','ctx={url:"https://same.example/unmanifested/"}'],
 ['all bases substituted','new URL("./",""+import.meta.url)','new URL("/unmanifested/",""+import.meta.url)'],
 ['worklet local alias','await o.audioWorklet.addModule(await C(base))','await o.audioWorklet.addModule(await C(o.url))']
]) {
 const f=fixture(), old=f.files.get('app-2.js').toString();
 if(!old.includes(from)) throw Error('replacement missed '+label);
 f.files.set('app-2.js',Buffer.from(old.replace(from,to)));
 console.log(label,JSON.stringify(run(f).errors));
}
`;
await import('data:text/javascript;base64,'+Buffer.from(src).toString('base64'));
console.log('URL resolution',new URL('capture-worker.js',new URL('/unmanifested/','https://same.example/call/assets/BUILD/app.js')).href);
