// SPDX-License-Identifier: AGPL-3.0-or-later
// Strict D3 call-invite fragment parser and composer (amendment-2026-12-06-h264-c3.md §3, §5).
// Pure: no DOM, no network, no storage, no timers. Errors are secret-free codes only.
//
// Fragment (no leading '#'): v=1&p=moq-e2ee-01-wip&kid=<u53>&k=<43 b64url>[&removedLabels=<b64url JSON>]
//                            &t=<jwt shape>&root=t/<owner b58 32B>/<room>&label=<label>&exp=<epoch s>
// Values are never percent-decoded: every field has a strict ASCII charset, so a byte that would
// need decoding is refused rather than interpreted. Unknown or duplicate fields reject the whole
// invite; nothing is truncated.
import { b58decode } from "./b58.ts";

export const PROFILE = "moq-e2ee-01-wip";
export const INVITE_MAX = 8192;
export const TOKEN_MAX = 4096;
export const REMOVED_MAX_CHARS = 4096;
export const REMOVED_MAX_ENTRIES = 32;
export const LABEL_RE = /^[A-Za-z0-9_-]{1,64}$/;
export const ROOM_RE = LABEL_RE; // Mjolnir.Relay.Mint @segment
const FIELDS = new Set(["v", "p", "kid", "k", "removedLabels", "t", "root", "label", "exp"]);
const REQUIRED = ["v", "p", "kid", "k", "t", "root", "label", "exp"] as const;
const B64URL = /^[A-Za-z0-9_-]+$/;
const JWT_SHAPE = /^[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+$/;
const U53 = /^(0|[1-9][0-9]{0,15})$/;
const POS = /^[1-9][0-9]{0,15}$/;

export type InviteError = "invite_invalid" | "invite_unsupported";

export interface InviteFields {
  kid: number;
  /** 32 secret bytes. The caller owns them and MUST zero them (credential.ts does, in `finally`). */
  key: Uint8Array<ArrayBuffer>;
  removedLabels: string[];
  token: string;
  root: string;
  owner: string;
  room: string;
  label: string;
  exp: number;
}

export type ParseResult = { ok: true; invite: InviteFields } | { ok: false; error: InviteError };

const bad = (error: InviteError = "invite_invalid"): ParseResult => ({ ok: false, error });

export function b64urlEncode(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

/** Canonical unpadded base64url only: the decoded bytes must re-encode to the identical text. */
export function b64urlDecode(text: string): Uint8Array<ArrayBuffer> | null {
  if (!B64URL.test(text) || text.length % 4 === 1) return null;
  let bin: string;
  try {
    bin = atob(text.replaceAll("-", "+").replaceAll("_", "/") + "===".slice((text.length + 3) % 4));
  } catch {
    return null;
  }
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  if (b64urlEncode(out) !== text) {
    out.fill(0);
    return null;
  }
  return out;
}

/** `t/<owner>/<room>` with a canonical base58 32-byte owner and a mint segment room. */
export function protectedRoot(root: unknown): { owner: string; room: string } | null {
  if (typeof root !== "string" || root.length > 256) return null;
  const parts = root.split("/");
  if (parts.length !== 3 || parts[0] !== "t" || !ROOM_RE.test(parts[2])) return null;
  const bytes = b58decode(parts[1]);
  if (!bytes || bytes.length !== 32) return null;
  return { owner: parts[1], room: parts[2] };
}

function removed(text: string): string[] | null {
  if (text.length > REMOVED_MAX_CHARS) return null;
  const bytes = b64urlDecode(text);
  if (!bytes) return null;
  let value: unknown;
  try {
    value = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
  } catch {
    return null;
  }
  if (!Array.isArray(value) || value.length > REMOVED_MAX_ENTRIES) return null;
  const seen = new Set<string>();
  for (const v of value) {
    if (typeof v !== "string" || !LABEL_RE.test(v) || seen.has(v)) return null;
    seen.add(v);
  }
  return [...seen];
}

export function parseInvite(fragment: string): ParseResult {
  if (typeof fragment !== "string" || fragment.length === 0 || fragment.length > INVITE_MAX) return bad();
  const map = new Map<string, string>();
  for (const part of fragment.split("&")) {
    const eq = part.indexOf("=");
    if (eq <= 0) return bad();
    const name = part.slice(0, eq);
    if (!FIELDS.has(name) || map.has(name)) return bad();
    map.set(name, part.slice(eq + 1));
  }
  for (const name of REQUIRED) if (!map.has(name)) return bad();
  if (map.get("v") !== "1" || map.get("p") !== PROFILE) return bad("invite_unsupported");

  const kidText = map.get("kid")!;
  const expText = map.get("exp")!;
  const token = map.get("t")!;
  const label = map.get("label")!;
  if (!U53.test(kidText) || !Number.isSafeInteger(Number(kidText))) return bad();
  if (!POS.test(expText) || !Number.isSafeInteger(Number(expText))) return bad();
  if (token.length > TOKEN_MAX || !JWT_SHAPE.test(token)) return bad();
  if (!LABEL_RE.test(label)) return bad();
  const where = protectedRoot(map.get("root"));
  if (!where) return bad();
  const removedText = map.get("removedLabels");
  const removedLabels = removedText === undefined ? [] : removed(removedText);
  if (!removedLabels) return bad();
  const kText = map.get("k")!;
  if (kText.length !== 43) return bad();
  const key = b64urlDecode(kText);
  if (!key || key.length !== 32) {
    key?.fill(0);
    return bad();
  }
  return {
    ok: true,
    invite: { kid: Number(kidText), key, removedLabels, token, root: map.get("root")!, owner: where.owner, room: where.room, label, exp: Number(expText) },
  };
}

export interface ComposeFields {
  kid: number;
  key: Uint8Array;
  removedLabels?: string[];
  token: string;
  root: string;
  label: string;
  exp: number;
}

/** The canonical fragment (without '#'), in fixed field order. Round-trips through parseInvite. */
export function composeInvite(f: ComposeFields): string {
  const parts = [`v=1`, `p=${PROFILE}`, `kid=${f.kid}`, `k=${b64urlEncode(f.key)}`];
  if (f.removedLabels && f.removedLabels.length) parts.push(`removedLabels=${b64urlEncode(new TextEncoder().encode(JSON.stringify(f.removedLabels)))}`);
  parts.push(`t=${f.token}`, `root=${f.root}`, `label=${f.label}`, `exp=${f.exp}`);
  const out = parts.join("&");
  const check = parseInvite(out);
  if (!check.ok) throw new Error("compose_invalid");
  check.invite.key.fill(0);
  return out;
}
