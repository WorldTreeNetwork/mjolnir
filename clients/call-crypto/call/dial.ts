// SPDX-License-Identifier: AGPL-3.0-or-later
// Reconnect r3, step S4 (openspec/changes/add-call-e2ee/proposal-2026-12-27-reconnect-r3.md §4.2,
// D1–D5; gate F5 of §7a). The dial port as the supervised core (S6) will see it, and the one rule
// that says when a dialed connection may be installed. No I/O and no pinned library here: the
// adapter that implements the port is page/dial.ts. Nothing imports this module on the page yet.

import type { Feed } from "./feed.ts";
import type { Cause } from "./pacing.ts";
import type { AnnouncementStream } from "./session.ts";

/** What one attempt is made of and bounded by. Input and output are its own and used once (D1). */
export interface DialOptions<I, O> {
  /** Where this connection's announcements and media arrive. */
  input: I;
  /** What this connection announces and serves. Empty when the dial starts (D5). */
  output: O;
  /** Gives the attempt up. Has no effect once the dial has resolved: `Transport.close` does that. */
  signal: AbortSignal;
  /** The attempt's limit, from this call. Not positive: the limit has passed, and nothing is dialed. */
  timeoutMs: number;
  /**
   * To be called for every transport constructed for this attempt, the pin's hedge included (§4.8,
   * the third count of T11). page/dial.ts does not call it: the pin has no hook for it.
   */
  opened?: () => void;
}

/**
 * A connection that a dial opened. It is a candidate until `usable` and stays the attempt's own:
 * `close()` ends all of it.
 */
export interface Transport {
  /**
   * Let go of the connection at once: the session is aborted, not drained, and the attempt's input
   * and output are closed. Synchronous, idempotent, throws nothing. No `onChange` call follows it.
   */
  close(): void;
  /** Why the connection is over, or undefined while it is open. A synchronous read (D2). */
  ended(): Cause | undefined;
  /**
   * Settles once the session is over, with what the relay said if it said anything. After a
   * `close()` of our own that is normally "lost", which is not a failure of the relay's: whoever
   * closed it knows, and does not charge it.
   */
  readonly closed: Promise<Cause>;
  /** The peer's SETUP has been read (D3). A session can carry announcements before that. */
  setup(): boolean;
  /**
   * The relay is answering announce requests. False from the moment it refused or reset one, with
   * the session still open: the feed then says nothing, and says it is synced.
   */
  discovering(): boolean;
  /** Called whenever `ended`, `setup` or `discovering` may have changed. Returns a disposer. */
  onChange(fn: () => void): () => void;
  /** Open this connection's announcement feed (for `collect` in ./feed.ts). */
  announcements(): AnnouncementStream;
}

export type Dialed<T extends Transport = Transport> = { ok: true; transport: T } | { ok: false; cause: Cause };

/** One attempt at one address. Never rejects. A failed one has closed its input and output. */
export type Dial<I, O, T extends Transport = Transport> = (url: string, o: DialOptions<I, O>) => Promise<Dialed<T>>;

/**
 * D3: whether `transport`, whose feed is `feed`, may be installed as far as the connection itself
 * can say. All five at the instant of the call: the session is open, the peer's SETUP is complete,
 * discovery works, the feed is open, and its initial set has been drained. The attempt's identity,
 * its limit, the admission and the call's end are the caller's (D4).
 */
export function usable(transport: Transport, feed: Feed): boolean {
  return transport.ended() === undefined && transport.setup() && transport.discovering() && !feed.closed && feed.ended === undefined && feed.synced;
}
