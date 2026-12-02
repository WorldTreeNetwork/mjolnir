// Test-only polyfill: WHATWG `WritableStreamDefaultController.signal` (aborted when the stream is
// aborted). Node and browsers ship it; Bun 1.3.14 does not, and the pinned moq mock transport
// (net/src/mock.ts) uses it. Upstream pins Bun >= 1.4. Product code does not use this API.
// Installs only when missing; import before anything that constructs a WritableStream.
const probe = (() => {
  let has = false;
  new WritableStream({ start: (c: any) => void (has = typeof c.signal === "object") });
  return has;
})();
if (!probe) {
  const Native = globalThis.WritableStream;
  class WithSignal<W> extends Native<W> {
    constructor(sink: UnderlyingSink<W> = {}, strategy?: QueuingStrategy<W>) {
      const ac = new AbortController();
      const wrapped: UnderlyingSink<W> = {
        start: (c) => {
          if (!(c as any).signal) Object.defineProperty(c, "signal", { value: ac.signal, configurable: true });
          return sink.start?.(c);
        },
        abort: (reason) => {
          ac.abort(reason);
          return sink.abort?.(reason);
        },
      };
      if (sink.write) wrapped.write = sink.write.bind(sink);
      if (sink.close) wrapped.close = sink.close.bind(sink);
      super(
        wrapped,
        strategy,
      );
    }
  }
  globalThis.WritableStream = WithSignal as typeof WritableStream;
}
export const writableSignalPolyfilled = !probe;
