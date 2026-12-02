// Test-only polyfill: WHATWG `WritableStreamDefaultController.signal`. Node and browsers ship it;
// Bun 1.3.14 does not, and the pinned moq mock transport (net/src/mock.ts:128-139) uses it to
// release a write that is waiting on backpressure. Upstream pins Bun >= 1.4; no such Bun is
// installed here. Product code does not use this API.
//
// Spec semantics reproduced: WritableStreamAbort signals the controller's abort signal
// SYNCHRONOUSLY when abort is requested, BEFORE waiting for an in-flight write, so a write that
// awaits the signal wakes (the sink's own abort() callback only runs after that write settles).
// Covered request paths: `stream.abort(r)` and `writer.abort(r)` (from `getWriter()`). Not
// covered: aborts originating inside `pipeTo`. Installs only when missing.
const native = (() => {
  let has = false;
  new WritableStream({ start: (c: any) => void (has = typeof c.signal === "object" && c.signal !== null) });
  return has;
})();
if (!native) {
  const Native = globalThis.WritableStream;
  class WithSignal<W> extends Native<W> {
    #ac: AbortController;
    constructor(sink: UnderlyingSink<W> = {}, strategy?: QueuingStrategy<W>) {
      const ac = new AbortController();
      const wrapped: UnderlyingSink<W> = {
        start: (c) => {
          if (!(c as any).signal) Object.defineProperty(c, "signal", { value: ac.signal, configurable: true });
          return sink.start?.(c);
        },
        abort: (reason) => {
          if (!ac.signal.aborted) ac.abort(reason);
          return sink.abort?.(reason);
        },
      };
      if (sink.write) wrapped.write = sink.write.bind(sink);
      if (sink.close) wrapped.close = sink.close.bind(sink);
      super(wrapped, strategy);
      this.#ac = ac;
    }
    #signal(reason: unknown): void {
      if (!this.#ac.signal.aborted) this.#ac.abort(reason);
    }
    override abort(reason?: unknown): Promise<void> {
      this.#signal(reason);
      return super.abort(reason);
    }
    override getWriter(): WritableStreamDefaultWriter<W> {
      const writer = super.getWriter();
      const abort = writer.abort.bind(writer);
      writer.abort = (reason?: unknown) => {
        this.#signal(reason);
        return abort(reason);
      };
      return writer;
    }
  }
  globalThis.WritableStream = WithSignal as typeof WritableStream;
}
export const writableSignalPolyfilled = !native;
