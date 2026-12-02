// Node native control versus Bun test-only shim: abort must wake an in-flight write.
const { writableSignalPolyfilled } = await import(`${process.argv[2]}/test-writable-signal.ts`);
let signal, started;
const ready = new Promise(r => { started = r; });
const stream = new WritableStream({
  start(c) { signal = c.signal; },
  write() { started(); return new Promise(r => signal.addEventListener('abort', r, {once:true})); },
});
const writer = stream.getWriter();
writer.write(new Uint8Array([1])).catch(() => {});
await ready;
const state = await Promise.race([writer.abort(new Error('stop')).then(()=>'settled'), new Promise(r=>setTimeout(()=>r('pending'),80))]);
console.log(JSON.stringify({runtime:process.versions.bun ? 'bun' : 'node', writableSignalPolyfilled, aborted:signal.aborted, abort:state}));
