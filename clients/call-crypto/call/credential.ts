// SPDX-License-Identifier: AGPL-3.0-or-later
// Content-secret custody (design D1/D3, amendment §3, §5). The secret is created or imported only
// here, in the call page, never at mint or on any server. Guests hold a non-extractable HKDF handle;
// the owner's raw bytes live only in the closure returned by `startOwnerCall`.
// Limits (stated, not hidden): JS strings (the fragment, a composed invite) cannot be wiped, and a
// non-extractable handle does not protect against malicious same-origin code.
import { composeInvite, parseInvite, type InviteError } from "./invite.ts";
import type { OwnerMint } from "./owner-token.ts";

/**
 * The one WebCrypto import the call needs, typed so DOM `SubtleCrypto` satisfies it directly. Key
 * bytes are `Uint8Array<ArrayBuffer>` (WebCrypto's `BufferSource` excludes SharedArrayBuffer views);
 * every key buffer here is a fresh, non-shared allocation.
 */
export interface Subtle {
  importKey(format: "raw", key: Uint8Array<ArrayBuffer>, alg: "HKDF", extractable: false, usages: ["deriveBits"]): Promise<CryptoKey>;
}

/** The one WebCrypto call the same-key check needs (injectable for custody tests). */
export interface KeyProbe {
  deriveBits(alg: { name: "HKDF"; hash: "SHA-256"; salt: Uint8Array<ArrayBuffer>; info: Uint8Array<ArrayBuffer> }, key: CryptoKey, length: 256): Promise<ArrayBuffer>;
}

const SAME_KEY_INFO = new TextEncoder().encode("mjolnir-call/v1/same-key-probe");

/**
 * Whether two non-extractable HKDF handles hold the same call secret (C3 R7): a 256-bit derivation
 * from each under a local, domain-separated info string (zero salt, distinct from every media/path/
 * name derivation), compared in full. Kid equality alone is not enough and is not used.
 *
 * Both outputs are key-derived secret material. Each settles independently (no lost sibling on
 * partial failure), every buffer that was produced is zeroed in `finally`, and any failure is the
 * bounded code `refresh_key_check_failed`. The result is never persisted or reported.
 */
export async function sameCallKey(probe: KeyProbe, a: CryptoKey, b: CryptoKey): Promise<{ ok: true; same: boolean } | { ok: false; error: "refresh_key_check_failed" }> {
  const derive = (k: CryptoKey) => probe.deriveBits({ name: "HKDF", hash: "SHA-256", salt: new Uint8Array(32), info: SAME_KEY_INFO }, k, 256).then((buf) => new Uint8Array(buf));
  const settled = await Promise.allSettled([derive(a), derive(b)]);
  const outs = settled.flatMap((r) => (r.status === "fulfilled" ? [r.value] : []));
  try {
    if (outs.length !== 2) return { ok: false, error: "refresh_key_check_failed" };
    const [x, y] = outs;
    let diff = x.length ^ y.length;
    for (let i = 0; i < Math.min(x.length, y.length); i++) diff |= x[i] ^ y[i];
    return { ok: true, same: diff === 0 };
  } finally {
    for (const o of outs) o.fill(0);
  }
}

export const contextFor = (owner: string, room: string, label: string) => `mjolnir-call/v1/${owner}/${room}/${label}`;

/** Import 32 bytes as a non-extractable HKDF key. Does not zero: callers zero in their own finally. */
export function importSecret(subtle: Subtle, bytes: Uint8Array<ArrayBuffer>): Promise<CryptoKey> {
  return subtle.importKey("raw", bytes, "HKDF", false, ["deriveBits"]);
}

export interface GuestCredential {
  secret: CryptoKey;
  kid: number;
  removedLabels: string[];
  token: string;
  root: string;
  owner: string;
  room: string;
  label: string;
  exp: number;
}

export type ImportError = InviteError | "invite_import_failed";

/** Parse, import, and zero the temporary key bytes in `finally`, on success and on failure. */
export async function admitInvite(fragment: string, subtle: Subtle): Promise<{ ok: true; credential: GuestCredential } | { ok: false; error: ImportError }> {
  const parsed = parseInvite(fragment);
  if (!parsed.ok) return parsed;
  const { key, ...rest } = parsed.invite;
  try {
    const secret = await importSecret(subtle, key);
    return { ok: true, credential: { secret, ...rest } };
  } catch {
    return { ok: false, error: "invite_import_failed" };
  } finally {
    key.fill(0);
  }
}

export interface OwnerCall {
  readonly kid: number;
  /** A fresh non-extractable handle for this page's own bridges. */
  handle(): Promise<CryptoKey>;
  /** Compose a guest (or self) invite fragment from a validated owner mint paste. */
  invite(mint: OwnerMint, removedLabels?: string[]): string;
  discard(): void;
  readonly discarded: boolean;
}

/** The owner's explicit start-call action: a fresh 32-byte secret, never reused for a later call. */
export function startOwnerCall(subtle: Subtle, random: (b: Uint8Array<ArrayBuffer>) => Uint8Array<ArrayBuffer>, kid = 1): OwnerCall {
  let raw: Uint8Array<ArrayBuffer> | null = random(new Uint8Array(32));
  const live = () => {
    if (!raw) throw new Error("call_discarded");
    return raw;
  };
  return {
    kid,
    async handle() {
      const copy = Uint8Array.from(live());
      try {
        return await importSecret(subtle, copy);
      } finally {
        copy.fill(0);
      }
    },
    invite(mint, removedLabels) {
      return composeInvite({ kid, key: live(), removedLabels, token: mint.token, root: mint.root, label: mint.label, exp: mint.expires });
    },
    discard() {
      raw?.fill(0);
      raw = null;
    },
    get discarded() {
      return raw === null;
    },
  };
}
