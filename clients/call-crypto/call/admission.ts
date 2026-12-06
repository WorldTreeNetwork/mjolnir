// SPDX-License-Identifier: AGPL-3.0-or-later
// Admission token custody, separate from content keys (design D1, amendment §3).
// A refresh replaces only the token used for the NEXT admission/reconnect. It is never a rekey (C4)
// and it never extends a guest's call-end: that deadline is fixed at the first admitted token's
// exp (Duke answer 6: no delegated renewal). The owner may extend its own session by minting.

export type Role = "owner" | "guest";
export type RefreshError = "refresh_wrong_call" | "refresh_wrong_label" | "refresh_expired" | "refresh_wrong_key";

export interface AdmissionToken {
  token: string;
  exp: number;
  root: string;
  label: string;
}

export class Admission {
  readonly role: Role;
  readonly root: string;
  readonly label: string;
  #token: string;
  #tokenExp: number;
  #deadline: number;

  constructor(role: Role, first: AdmissionToken) {
    this.role = role;
    this.root = first.root;
    this.label = first.label;
    this.#token = first.token;
    this.#tokenExp = first.exp;
    this.#deadline = first.exp;
  }

  /** Token for the next WebTransport admission. Only ever sent to the selected configured relay. */
  get token() {
    return this.#token;
  }

  /** Expiry of the CURRENT admission token: a separate constraint from the call's end. */
  get tokenExp() {
    return this.#tokenExp;
  }

  /** Whether the current token can still admit a (re)connection. */
  admissible(nowSec: number) {
    return nowSec < this.#tokenExp && !this.ended(nowSec);
  }

  /** Epoch seconds when this page's call ends. Guests: fixed at first admission, immutable. */
  get deadline() {
    return this.role === "guest" ? this.#deadline : this.#tokenExp;
  }

  secondsLeft(nowSec: number) {
    return Math.max(0, this.deadline - nowSec);
  }

  ended(nowSec: number) {
    return nowSec >= this.deadline;
  }

  /**
   * Refresh with a newly pasted token. `sameKey` is the caller's statement that the paste carried the
   * active content credential (same kid/key); a different credential is a replacement (C4/I1), which
   * C3 does not perform in-session: it leaves and rejoins.
   */
  refresh(next: AdmissionToken, nowSec: number, sameKey: boolean): { ok: true } | { ok: false; error: RefreshError } {
    if (next.root !== this.root) return { ok: false, error: "refresh_wrong_call" };
    if (next.label !== this.label) return { ok: false, error: "refresh_wrong_label" };
    if (!sameKey) return { ok: false, error: "refresh_wrong_key" };
    if (next.exp <= nowSec) return { ok: false, error: "refresh_expired" };
    // The guest's call end never moves, in either direction (R7); a shorter replacement only limits
    // when this token can admit (`admissible`).
    this.#token = next.token;
    this.#tokenExp = next.exp;
    return { ok: true };
  }
}
