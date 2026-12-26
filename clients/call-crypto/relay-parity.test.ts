// SPDX-License-Identifier: AGPL-3.0-or-later
// Relay list parity between the page and the controller (call delivery review 2026-12-26,
// finding 7). The controller renders MJOLNIR_CALL_RELAYS into the page, and the page refuses to
// run on any item parseRelays rejects, so the controller must refuse every such value at startup.
// relay-parity-vectors.json is the one list both sides run: here against the real parser, and in
// test/mjolnir/call_relay_parity_test.exs against Mjolnir.CallPage.parse_relays/1.
//
// Run from clients/call-crypto, like every suite here (scripts/test.sh does):
//   node --test relay-parity.test.ts        bun test relay-parity.test.ts
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { parseRelays } from "./call/relay-config.ts";

type Case = { config: string; browser: string[] | null; controller: string[] | null; note?: string };
const file = JSON.parse(readFileSync("relay-parity-vectors.json", "utf8")) as { schema: string; cases: Case[] };

function browser(config: string): string[] | null {
  const r = parseRelays(config);
  return r.ok ? r.relays : null;
}

test("the vector file is the parity schema and has both kinds of case", () => {
  assert.equal(file.schema, "mjolnir-call-relay-parity/1");
  assert.ok(file.cases.some((c) => c.browser === null));
  assert.ok(file.cases.some((c) => c.controller !== null));
  assert.equal(new Set(file.cases.map((c) => c.config)).size, file.cases.length, "duplicate config");
});

test("parseRelays gives the recorded browser result for every case", () => {
  for (const c of file.cases) assert.deepEqual(browser(c.config), c.browser, JSON.stringify(c.config));
});

test("no recorded case lets the controller accept what the browser refuses", () => {
  for (const c of file.cases) {
    if (c.browser === null) assert.equal(c.controller, null, JSON.stringify(c.config));
    if (c.controller !== null) assert.deepEqual(c.controller, c.browser, JSON.stringify(c.config));
  }
});

test("the page accepts the list exactly as the controller renders it", () => {
  // Mjolnir.CallPage.render_shell/2 joins the accepted relays with one space.
  for (const c of file.cases) {
    if (c.controller !== null) assert.deepEqual(browser(c.controller.join(" ")), c.controller, JSON.stringify(c.config));
  }
});

test("the two discrepancies the review reproduced are refused", () => {
  for (const config of ["https://999.999.999.999:443", "https://127.1:443"]) {
    assert.equal(browser(config), null);
    assert.equal(file.cases.find((c) => c.config === config)?.controller, null);
  }
});
