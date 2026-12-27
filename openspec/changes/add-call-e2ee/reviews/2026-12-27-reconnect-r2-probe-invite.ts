// Round-2 reconnect proposal probe (proposal-2026-12-27-reconnect-r2.md, run E4). Not a product test.
// Run: copy into clients/call-crypto/ as e4.test.ts, then `node --test ./e4.test.ts`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { webcrypto } from "node:crypto";
import { b58encode } from "./call/b58.ts";
import { admitInvite, sameCallKey, startOwnerCall } from "./call/credential.ts";
import { parseOwnerMint } from "./call/owner-token.ts";
import { OwnerInvites } from "./call/owner-invites.ts";
import { Admission } from "./call/admission.ts";

const subtle = webcrypto.subtle as any;
const OWNER = b58encode(new Uint8Array(32).fill(7));
const ROOT = `t/${OWNER}/room1`;
const mintJson = (label: string, expires: number, token = "aaa.bbb.ccc") => JSON.stringify({ token, expires, root: ROOT, publish: `${label}/**`, subscribe: "**", kind: "protected" });

test("E4 today's composer and Refresh against a normal fresh guest invite", async () => {
  const owner = startOwnerCall(subtle, (b) => webcrypto.getRandomValues(b));
  const self = parseOwnerMint(mintJson("host", 2000), { nowSec: 1000 }) as any;
  let n = 0;
  const invites = new OwnerInvites(owner, self.mint, () => `guest-n${++n}`);
  // First invite, label guest-n1, expiring at 2000.
  const first = invites.compose(mintJson("guest-n1", 2000), 1000) as any;
  assert.equal(first.ok, true);
  const g = (await admitInvite(first.fragment, subtle)) as any;
  const adm = new Admission("guest", { token: g.credential.token, exp: g.credential.exp, root: g.credential.root, label: g.credential.label });
  // (a) Same-label reissue: the composer refuses it.
  const again = invites.compose(mintJson("guest-n1", 5000, "ddd.eee.fff"), 1500);
  // (b) The normal fresh invite: the composer's next label.
  const fresh = invites.compose(mintJson(invites.label, 5000, "ggg.hhh.iii"), 1500) as any;
  const f = (await admitInvite(fresh.fragment, subtle)) as any;
  const same = await sameCallKey(subtle, f.credential.secret, g.credential.secret);
  const refresh = adm.refresh({ token: f.credential.token, exp: f.credential.exp, root: f.credential.root, label: f.credential.label }, 1500, (same as any).same);
  // (c) After the guest deadline: even a same-label token cannot move it.
  const forced = new Admission("guest", { token: "a.b.c", exp: 2000, root: ROOT, label: "guest-n1" });
  const late = forced.refresh({ token: "x.y.z", exp: 5000, root: ROOT, label: "guest-n1" }, 2100, true);
  // (d) The fresh invite as a NEW join: a new Admission from the pasted invite alone.
  const joined = new Admission("guest", { token: f.credential.token, exp: f.credential.exp, root: f.credential.root, label: f.credential.label });
  console.log("E4", JSON.stringify({ sameLabelReissue: again, freshLabel: fresh.label, sameKey: same, refreshWithFresh: refresh, lateSameLabel: { result: late, endedAt2100: forced.ended(2100), deadline: forced.deadline }, newJoin: { label: joined.label, deadline: joined.deadline, admissibleAt2100: joined.admissible(2100), sameRoot: joined.root === adm.root } }));
  assert.deepEqual(again, { ok: false, error: "mint_paste_label_used" });
  assert.deepEqual(refresh, { ok: false, error: "refresh_wrong_label" });
  assert.equal(forced.ended(2100), true);
  assert.equal(joined.admissible(2100), true);
});
