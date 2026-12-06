import { test } from "node:test";
import assert from "node:assert/strict";
import { Track, Time } from "@moq/net";
import { Duration } from "@moq/clock";
for (const maxAge of [undefined, null, Duration.millis(60000)]) test(`late delivery maxAge=${maxAge === undefined ? "default-zero" : maxAge === null ? "null" : "60000"}`, async () => {
 const t = new Track.Producer("video"); t.accept({timescale: 1000 as Time.Timescale, ...(maxAge === undefined ? {} : {maxAge})});
 const s = t.subscribe({delay: {max: Duration.millis(60000)}});
 const write = (k: bigint) => { const g=t.createGroup(k); g.writeFrame({payload: new TextEncoder().encode(String(k)), timestamp: Time.Timestamp.fromMillis(Number(k))}); g.finish(); };
 write(20000n); const top=await s.recvGroup(); assert.equal(top?.start,20000n); assert.ok(await top!.readFrame());
 write(19999n);
 const result=await Promise.race([s.recvGroup(),new Promise<undefined>(r=>setTimeout(r,100))]);
 assert.equal(result?.start,maxAge === undefined ? undefined : 19999n);
 if(result) assert.equal(new TextDecoder().decode((await result.readFrame())!.payload),"19999");
 console.log(`maxAge=${maxAge === undefined ? "default-zero" : maxAge === null ? "null" : "60000"}, late=${result?.start}`);
 s.close(); t.close();
});
