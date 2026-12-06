// SPDX-License-Identifier: AGPL-3.0-or-later
// C3 server/build review R6: policy.mjs validateHeaders against the shared vectors (the same file
// call_page.ex and check-page.py are checked against), and the shipped policy loads.
//   node --test page/policy.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { validateHeaders } from "./policy.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const vectors = JSON.parse(readFileSync(join(here, "headers-vectors.json"), "utf8"));

test("shared header-schema vectors", () => {
  assert.ok(vectors.length >= 30);
  for (const v of vectors) {
    let got = "ok";
    try {
      validateHeaders(v.spec);
    } catch (e) {
      got = e.message;
    }
    assert.equal(got, v.want, v.name);
  }
});

test("the shipped security-headers.json is valid", () => {
  validateHeaders(JSON.parse(readFileSync(join(here, "security-headers.json"), "utf8")));
});
