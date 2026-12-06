// SPDX-License-Identifier: AGPL-3.0-or-later
// The owner's guest invitations, before and during the call (C3 product review R8, amendment §3).
//
// One instance per owner call, shared by the ready view and the in-call view, so the issued labels
// survive joining. It composes invites only from the SAME private owner credential (`OwnerCall`) and
// a validated `mj relay token` paste for the same root. It adds no in-page mint, no owner bearer token
// and no API. A different content key is still leave/rejoin; same-session replacement is I1/C4.
import type { OwnerCall } from "./credential.ts";
import { parseOwnerMint, type OwnerMint, type OwnerMintError } from "./owner-token.ts";

export type OwnerInviteError = OwnerMintError | "mint_paste_label_used" | "invite_unavailable";

export class OwnerInvites {
  readonly #owner: OwnerCall;
  readonly #self: OwnerMint;
  readonly #next: () => string;
  readonly #issued = new Set<string>();
  #label: string;

  constructor(owner: OwnerCall, self: OwnerMint, nextLabel: () => string) {
    this.#owner = owner;
    this.#self = self;
    this.#next = nextLabel;
    this.#label = nextLabel();
  }

  /** The label the next `mj relay token` command should use. Advances after each invite. */
  get label(): string {
    return this.#label;
  }

  /**
   * Compose an invite fragment from the guest's mint paste. Refused: another root, the owner's own
   * label, a label that already has an invite in this call (two participants on one label would
   * supersede each other), or a discarded owner key.
   */
  compose(paste: string, nowSec: number): { ok: true; fragment: string; label: string } | { ok: false; error: OwnerInviteError } {
    if (this.#owner.discarded) return { ok: false, error: "invite_unavailable" };
    const r = parseOwnerMint(paste, { nowSec, root: this.#self.root });
    if (!r.ok) return r;
    const label = r.mint.label;
    if (label === this.#self.label) return { ok: false, error: "mint_paste_label" };
    if (this.#issued.has(label)) return { ok: false, error: "mint_paste_label_used" };
    let fragment: string;
    try {
      fragment = this.#owner.invite(r.mint);
    } catch {
      return { ok: false, error: "invite_unavailable" };
    }
    this.#issued.add(label);
    this.#label = this.#next();
    return { ok: true, fragment, label };
  }
}
