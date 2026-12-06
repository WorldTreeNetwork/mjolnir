// Reuse the checked-in positive fixture; substitute at existing loading sites (no extra sites).
import fs from 'node:fs';
import { pathToFileURL } from 'node:url';
const root=process.cwd();
let src=fs.readFileSync(root+'/clients/call-crypto/page/closure.test.mjs','utf8').split('test("positive:')[0];
src=src.replace('"./closure.mjs"',JSON.stringify(pathToFileURL(root+'/clients/call-crypto/page/closure.mjs').href));
src+=`
for (const [label, from, to] of [
 ['control', 'new Worker(await W(base))', 'new Worker(await W(base))'],
 ['computed worker', 'new Worker(await W(base))', 'new Worker(ctx.workerUrl)'],
 ['absolute extensionless worker', 'new Worker(await W(base))', 'new Worker("/unmanifested-worker")'],
 ['computed worklet', 'addModule(await C(base))', 'addModule(ctx.moduleUrl)'],
 ['absolute extensionless worklet', 'addModule(await C(base))', 'addModule("/unmanifested-worklet")'],
 ['wrong hosted base', 'new URL(\\\`capture-worker.js\\\`,e)', 'new URL(\\\`capture-worker.js\\\`,"https://elsewhere.example/")']
]) {
 const f=fixture();
 const old=f.files.get('app-2.js').toString();
 if (!old.includes(from)) throw new Error('probe replacement missed '+label);
 f.files.set('app-2.js',Buffer.from(old.replace(from,to)));
 const result=run(f); console.log(label,JSON.stringify(result.errors));
 if (result.errors.length) throw new Error('expected observed acceptance for '+label);
}
`;
await import('data:text/javascript;base64,'+Buffer.from(src).toString('base64'));
