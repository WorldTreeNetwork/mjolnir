// SPDX-License-Identifier: AGPL-3.0-or-later
// Ownership for asynchronous call work (C3 product review R1).
//
// Every resource the call page acquires after an `await` (a transport, a capture track, an encoder,
// a reader, a publisher) is handed to a Lifetime with `adopt`. If the Lifetime is still open it
// keeps the release function; if it has already closed (leave, expiry, replacement), the resource
// is released IMMEDIATELY and `adopt` returns undefined, so the caller stops. That one check after
// every await is the attempt authority: a late result can never revive a closed call.
//
// Closing is irreversible and idempotent; releases run once, newest first, and a throwing release
// never prevents the others. A child Lifetime closes with its parent.

const safely = (fn: () => void) => {
  try {
    fn();
  } catch {
    // A release must not stop the rest of teardown.
  }
};

export class Lifetime {
  #closed = false;
  #owned: (() => void)[] = [];
  #detach: (() => void) | undefined;

  constructor(parent?: Lifetime) {
    if (parent) {
      const d = parent.adopt(() => this.close());
      if (d === undefined) this.#closed = true;
      else this.#detach = d;
    }
  }

  get closed(): boolean {
    return this.#closed;
  }

  /**
   * Take ownership of `release`. Returns a disposer that releases now and forgets it, or undefined
   * when this Lifetime is already closed, in which case `release` has already run.
   */
  adopt(release: () => void): (() => void) | undefined {
    if (this.#closed) {
      safely(release);
      return undefined;
    }
    let done = false;
    const once = () => {
      if (done) return;
      done = true;
      const i = this.#owned.indexOf(once);
      if (i >= 0) this.#owned.splice(i, 1);
      safely(release);
    };
    this.#owned.push(once);
    return once;
  }

  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    for (const r of this.#owned.splice(0).reverse()) r();
    const d = this.#detach;
    this.#detach = undefined;
    d?.();
  }
}
