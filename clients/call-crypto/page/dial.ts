// SPDX-License-Identifier: AGPL-3.0-or-later
// Reconnect r3, step S4 (openspec/changes/add-call-e2ee/proposal-2026-12-27-reconnect-r3.md §4.2,
// D1–D5; gate F5 of §7a): the dial port of ../call/dial.ts over the pinned @moq/net. Nothing imports
// this module yet; today's page dials in ./call-session.ts and is not changed.
//
// A dial is one attempt with its own input, its own outgoing origin, a signal and one limit. It
// ends as a `Line` or as one of five causes. No error object, message, close reason or URL leaves
// this file: the pin builds errors that quote the relay's reason, and the URL carries the token.
import { Connection, Error as NetErrors, SessionCode, type Broadcast as NetBroadcast, type Origin, type Path } from "@moq/net";
import { Duration } from "@moq/clock";
import { followConnector } from "../bridge.ts";
import type { Dial, Transport } from "../call/dial.ts";
import type { Cause } from "../call/pacing.ts";
import type { AnnouncementStream } from "../call/session.ts";

type Session = Awaited<ReturnType<typeof Connection.connect>>;
/** What a DecryptBridge asks for a broadcast (bridge.ts `DecryptOptions.connect`). */
export type Connector = (epoch: string, signal: AbortSignal) => Promise<NetBroadcast.Consumer | undefined>;

/** Run one step of a release; what it throws is nobody's to act on and must not skip the next. */
const quiet = (step: () => void): void => {
  try {
    step();
  } catch {
    // discarded: see above
  }
};

/**
 * D2. The class first, the number second: a stream's code and a session's are different registries,
 * and the pin's own `ProtocolViolation` carries a session code for what WE closed with. `null` is a
 * clean close. Whatever is not listed is `lost`.
 */
export function causeOf(e: unknown): Cause {
  if (!(e instanceof NetErrors.Session)) return "lost";
  switch (e.code) {
    case SessionCode.Unauthorized:
    case SessionCode.MalformedAuthToken:
      return "refused";
    case SessionCode.Expired:
      return "expired";
    case SessionCode.TooManyRequests:
      return "busy";
    case SessionCode.Version:
      return "incompatible";
    default:
      return "lost";
  }
}

/** One established session with the input and the output of the attempt that opened it. */
export class Line implements Transport {
  readonly closed: Promise<Cause>;
  #session: Session;
  #input: Origin.Producer;
  #output: Origin.Producer;
  #setup = false;
  #released = false;
  #listeners = new Set<() => void>();
  #unwatch: () => void;
  /** How to end each connector call that has not settled. */
  #calls = new Set<() => void>();

  constructor(session: Session, input: Origin.Producer, output: Origin.Producer) {
    this.#session = session;
    this.#input = input;
    this.#output = output;
    const changed = () => {
      // A copy, so a listener may add or remove. Membership is checked again: close() drops the
      // set, and no listener after that call may run (call/dial.ts: close, no onChange follows it).
      for (const fn of [...this.#listeners]) {
        if (this.#listeners.has(fn)) quiet(fn);
      }
    };
    // Subscribed in the step that made the line, so no end can fall between the two.
    this.closed = Promise.resolve(session.closed.then((e) => (changed(), causeOf(e))));
    this.#unwatch = input.discovery.subscribe(changed);
    // Settles when the peer's SETUP was read; its value is the peer's to choose and is not looked
    // at. It also settles when the session ends without one, and `ended()` is then the answer.
    void session.peerImplementation.then(() => {
      this.#setup = true;
      changed();
    });
  }

  ended(): Cause | undefined {
    const e = this.#session.closed.peek();
    // After our own close the pin takes a step or more to say so; the line is over all the same.
    return e === undefined ? (this.#released ? "lost" : undefined) : causeOf(e);
  }

  setup(): boolean {
    return this.#setup;
  }

  discovering(): boolean {
    // Of this attempt's input, which only this session feeds: undefined once the session is gone,
    // which the pin says a step or more after our own close.
    return !this.#released && this.#input.discovery.peek() === true;
  }

  onChange(fn: () => void): () => void {
    if (this.#released) return () => {};
    // A wrapper per call, so that one function given twice is two listeners.
    const listener = () => fn();
    this.#listeners.add(listener);
    return () => void this.#listeners.delete(listener);
  }

  /**
   * Here and not on the input, because an origin no session feeds yet calls its empty set synced:
   * a feed opened before the dial resolved would have been "drained" of nothing.
   */
  announcements(): AnnouncementStream {
    const ann = this.#input.announced();
    return {
      next: () => ann.next(),
      synced: () => ann.synced.peek(),
      onSynced: (fn) => ann.synced.subscribe(() => fn()),
      close: () => ann.close(),
    };
  }

  /**
   * The connector of a DecryptBridge that reads from this line. A call is over in the step in which
   * its own signal aborts or the line is closed, whichever is first: its follow is closed, the line
   * keeps nothing of it, and its promise resolves with undefined (`mjolnir-tpwg`: a call that never
   * settles keeps the reader that made it).
   */
  connector(pathFor: (epoch: string) => Path.Valid): Connector {
    return async (epoch, signal) => {
      if (this.#released || signal.aborted) return undefined;
      const call = new AbortController();
      const end = () => {
        settled();
        call.abort();
      };
      const settled = () => {
        this.#calls.delete(end);
        signal.removeEventListener("abort", end);
      };
      this.#calls.add(end);
      signal.addEventListener("abort", end, { once: true });
      try {
        const remote = await followConnector(this.#input, pathFor)(epoch, call.signal);
        // Ended between the pin's answer and this step: the caller has given it up.
        if (call.signal.aborted) return void quiet(() => remote?.close());
        return remote;
      } finally {
        settled();
      }
    };
  }

  /** Connector calls that have not settled. */
  get connecting(): number {
    return this.#calls.size;
  }

  close(): void {
    if (this.#released) return;
    this.#released = true;
    this.#listeners.clear();
    quiet(this.#unwatch);
    // The session first, and aborted: a graceful close drains for up to a second, and closing the
    // output on a live session would announce its withdrawals.
    quiet(() => this.#session.abort());
    for (const end of [...this.#calls]) quiet(end);
    quiet(() => this.#input.close());
    quiet(() => this.#output.close());
  }
}

export interface DialDeps {
  /** The pin's one-shot connect. */
  connect?: typeof Connection.connect;
  /** A monotonic clock in milliseconds. */
  now?: () => number;
}

export function dialer(deps: DialDeps = {}): Dial<Origin.Producer, Origin.Producer, Line> {
  const connect = deps.connect ?? Connection.connect;
  const now = deps.now ?? (() => performance.now());
  return async (url, { input, output, signal, timeoutMs }) => {
    const failed = (cause: Cause) => {
      quiet(() => input.close());
      quiet(() => output.close());
      return { ok: false, cause } as const;
    };
    // The pin reads a timeout of zero as "wait for ever".
    if (signal.aborted || !(timeoutMs > 0 && Number.isFinite(timeoutMs))) return failed("lost");
    const started = now();
    let session: Session;
    try {
      session = await connect({
        url: new URL(url),
        websocket: { enabled: false },
        publish: output.consume(),
        consume: input,
        timeout: Duration.millis(timeoutMs),
        signal,
      });
    } catch (e) {
      // Our own abort is no answer of the relay's, whatever was given as its reason.
      return failed(signal.aborted ? "lost" : causeOf(e));
    }
    // The pin heeds neither the signal nor the limit once it has resolved, and a timer that was
    // not dispatched does not make a late session a timely one.
    if (signal.aborted || now() - started >= timeoutMs) {
      quiet(() => session.abort());
      return failed("lost");
    }
    return { ok: true, transport: new Line(session, input, output) };
  };
}
