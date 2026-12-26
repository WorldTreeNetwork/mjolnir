// SPDX-License-Identifier: AGPL-3.0-or-later
// add-call-e2ee C3 R1: the run's final line and exit code, recomputed from the browsers' result
// files against the coverage matrix (r1-checks.mjs). Started by scripts/c3/r1-browser-exec.sh.
//
//   node r1-verdict.mjs MODE "chromium firefox" INFRA_RC DIR     # reads DIR/r1-<browser>.json
//
// Exit: 0 every required cell passed (or a diagnostic run with no failure), 1 failure, 4 incomplete.
import fs from "node:fs";
import { verdict } from "./r1-checks.mjs";

const [mode, browsers, infra, dir] = process.argv.slice(2);
if (!mode || !browsers || !dir || !/^\d+$/.test(infra ?? "")) {
  console.error('usage: r1-verdict.mjs MODE "BROWSERS" INFRA_RC DIR');
  process.exit(2);
}
const requested = [...new Set(browsers.split(/\s+/).filter(Boolean))];
const outputs = {};
for (const b of requested) {
  try {
    outputs[b] = JSON.parse(fs.readFileSync(`${dir}/r1-${b}.json`, "utf8"));
  } catch (e) {
    console.log(`${b}: ${e.code ?? e.name} reading its result`);
  }
}
const v = verdict({ mode, requested, outputs, infraRc: Number(infra) });
for (const f of v.fail) console.log(`FAILED ${f}`);
for (const s of Object.values(v.summaries)) if (s.unmet.length) console.log(`NOT MET (${s.browser}, diagnostic): ${s.unmet.join(" ")}`);
console.log(v.line);
process.exit(v.exit);
