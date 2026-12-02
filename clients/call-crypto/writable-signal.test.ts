// Pending-abort control for the WHATWG controller signal: Node uses its native implementation,
// Bun 1.3.14 the test-only shim. A write awaiting the signal must wake when abort is requested.
import "./test-writable-signal.ts";
import { test } from "node:test";
import assert from "node:assert/strict";

async function held(via: "writer" | "stream") {
  let signal!: AbortSignal;
  let started!: () => void;
  const ready = new Promise<void>((r) => (started = r));
  let sinkAbort = 0;
  const stream = new WritableStream<Uint8Array>({
    start(c: any) {
      signal = c.signal;
    },
    write() {
      started();
      return new Promise<void>((r) => signal.addEventListener("abort", () => r(), { once: true }));
    },
    abort() {
      sinkAbort++;
    },
  });
  const writer = stream.getWriter();
  const write = writer.write(new Uint8Array([1])).then(() => "resolved", () => "rejected");
  await ready;
  const reason = new Error("stop");
  const abort =
    via === "writer"
      ? writer.abort(reason)
      : (writer.releaseLock(), stream.abort(reason));
  const state = await Promise.race([abort.then(() => "settled"), new Promise((r) => setTimeout(() => r("pending"), 200))]);
  return { aborted: signal.aborted, reason: signal.reason === reason, abort: state, write: await Promise.race([write, new Promise((r) => setTimeout(() => r("pending"), 50))]), sinkAbort };
}

for (const via of ["writer", "stream"] as const)
  test(`S1 held write wakes on ${via}.abort (runtime ${typeof (globalThis as any).Bun === "object" ? "bun shim" : "node native"})`, async () => {
    const r = await held(via);
    assert.deepEqual(r, { aborted: true, reason: true, abort: "settled", write: "resolved", sinkAbort: 1 });
  });
