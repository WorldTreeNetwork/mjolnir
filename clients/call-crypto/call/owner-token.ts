// SPDX-License-Identifier: AGPL-3.0-or-later
// Owner paste of `mj relay token <room> <label> --json` output (amendment §3, advise 38840270 A3).
// This parses the OUTER mint response (lib/mjolnir/relay/mint.ex: token, expires, root, publish,
// subscribe, relay_host, kind), NOT the signed JWT claims (exp, array publish/subscribe). The JWT is
// never decoded: the relay verifies admission; this only routes and checks call context.
// Extra response fields are accepted and ignored; `relay_host` is never a destination.
import { LABEL_RE, TOKEN_MAX, protectedRoot } from "./invite.ts";

export const OWNER_PASTE_MAX = 16384;
const JWT_SHAPE = /^[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+$/;

export type OwnerMintError =
  | "mint_paste_invalid"
  | "mint_paste_kind"
  | "mint_paste_root"
  | "mint_paste_label"
  | "mint_paste_root_mismatch"
  | "mint_paste_expired";

export interface OwnerMint {
  token: string;
  expires: number;
  root: string;
  owner: string;
  room: string;
  label: string;
}

export interface MintExpect {
  /** The active call's root once one is established; every later mint must match it. */
  root?: string;
  /** A label the owner asked for, if the UI collected one. Otherwise it is read from `publish`. */
  label?: string;
  /** Epoch seconds now. */
  nowSec: number;
}

export function parseOwnerMint(text: string, expect: MintExpect): { ok: true; mint: OwnerMint } | { ok: false; error: OwnerMintError } {
  const fail = (error: OwnerMintError) => ({ ok: false as const, error });
  if (typeof text !== "string" || text.length === 0 || text.length > OWNER_PASTE_MAX) return fail("mint_paste_invalid");
  let body: unknown;
  try {
    body = JSON.parse(text);
  } catch {
    return fail("mint_paste_invalid");
  }
  if (!body || typeof body !== "object" || Array.isArray(body)) return fail("mint_paste_invalid");
  const b = body as Record<string, unknown>;
  if (typeof b.token !== "string" || b.token.length > TOKEN_MAX || !JWT_SHAPE.test(b.token)) return fail("mint_paste_invalid");
  if (typeof b.expires !== "number" || !Number.isSafeInteger(b.expires) || b.expires <= 0) return fail("mint_paste_invalid");
  // `kind` omitted means protected (mint default); anything else present must be "protected".
  if (b.kind !== undefined && b.kind !== "protected") return fail("mint_paste_kind");
  if (typeof b.root === "string" && b.root.split("/")[2] === "~open") return fail("mint_paste_kind");
  const where = protectedRoot(b.root);
  if (!where) return fail("mint_paste_root");
  if (typeof b.publish !== "string" || !b.publish.endsWith("/**")) return fail("mint_paste_label");
  const label = b.publish.slice(0, -3);
  if (!LABEL_RE.test(label)) return fail("mint_paste_label");
  if (expect.label !== undefined && expect.label !== label) return fail("mint_paste_label");
  if (expect.root !== undefined && expect.root !== b.root) return fail("mint_paste_root_mismatch");
  if (b.expires <= expect.nowSec) return fail("mint_paste_expired");
  return { ok: true, mint: { token: b.token, expires: b.expires, root: b.root as string, owner: where.owner, room: where.room, label } };
}
