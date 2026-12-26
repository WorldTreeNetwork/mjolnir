// The one list of test files, scripts/test-manifest.json, and the checks scripts/test.sh makes with it.
//   check                               every listed file exists, every test file in the tree is listed
//   files STEP                          the step's files, as exact ./paths
//   count STEP LOG [JUNIT] [VARIANT]    executed tests per file against the listed counts
//   accounted STEP...                   the steps test.sh ran or reported NOT RUN are the listed ones
// "Executed" is passed or failed; a skipped or todo test is not executed. Fewer than listed fails.
// More than listed passes with a note to raise the count.
import { existsSync, lstatSync, readFileSync, readdirSync } from "node:fs";
import { basename, dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = process.env.TEST_MANIFEST_ROOT ?? join(dirname(fileURLToPath(import.meta.url)), "..");
const { steps } = JSON.parse(readFileSync(join(root, "scripts", "test-manifest.json"), "utf8"));
const errors = [];
const bad = (m) => errors.push(m);

// Installed, generated or recorded trees. lowered/ is a copy made by scripts/lowered-budget.sh.
const EXCLUDED = new Set(["node_modules", "lowered", "logs", "__pycache__", ".page-build"]);
const NAMED = /\.(test|spec)\.[a-z]+$|_test\.[a-z]+$|^test_.*\.py$/;
// A file that uses a test runner is a test file whatever its name is.
const USES_RUNNER = /(from|import|require\()\s*["'](node:test|bun:test)["']|^\s*(import unittest|from unittest)/m;

function discover(dir = root, out = []) {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    if (EXCLUDED.has(e.name)) continue;
    const p = join(dir, e.name);
    if (e.isDirectory()) discover(p, out);
    else if (e.isFile() && (NAMED.test(e.name) || (/\.([cm]?[jt]sx?|py)$/.test(e.name) && USES_RUNNER.test(readFileSync(p, "utf8"))))) out.push(relative(root, p).split(sep).join("/"));
  }
  return out;
}

function check() {
  const listed = new Set();
  for (const [name, s] of Object.entries(steps)) {
    for (const [f, n] of Object.entries(s.files)) {
      if (!/^[A-Za-z0-9_@./-]+$/.test(f)) bad(`${name}: unusable file name ${f}`);
      if (!Number.isSafeInteger(n) || n < 1) bad(`${name}: ${f} needs a count of at least 1`);
      listed.add(f);
      const p = join(root, f);
      if (!existsSync(p) || !lstatSync(p).isFile()) bad(`${name}: listed file missing: ${f}`);
    }
    for (const v of Object.values(s.variants ?? {})) for (const f of Object.keys(v)) if (!(f in s.files)) bad(`${name}: variant names unlisted ${f}`);
  }
  const found = discover();
  for (const f of found) if (!listed.has(f)) bad(`no step runs ${f}: add it to scripts/test-manifest.json`);
  if (!errors.length) console.log(`manifest: ${found.length} test files in the tree, all listed, ${Object.keys(steps).length} steps`);
}

const attr = (tag, k) => new RegExp(`\\s${k}="([^"]*)"`).exec(tag)?.[1];

/** file -> {executed, skipped, failed}, from what the runner wrote. */
function results(s, log, junit) {
  const files = Object.keys(s.files);
  const out = new Map(files.map((f) => [f, { executed: 0, skipped: 0, failed: 0 }]));
  if (s.count === "junit") {
    if (!existsSync(junit)) return out;
    for (const m of readFileSync(junit, "utf8").matchAll(/<testcase\b(?:[^>"]|"[^"]*")*?(\/>|>[\s\S]*?<\/testcase>)/g)) {
      const raw = attr(m[0], "file") ?? "";
      const f = raw.startsWith("/") ? relative(root, raw) : raw.replace(/^\.\//, "");
      const r = out.get(f) ?? out.set(f, { executed: 0, skipped: 0, failed: 0 }).get(f);
      if (/<skipped\b/.test(m[1])) r.skipped++;
      else (r.executed++, /<(failure|error)\b/.test(m[1]) && r.failed++);
    }
    return out;
  }
  // One file, counted from its printed result.
  const text = readFileSync(log, "utf8");
  const num = (re) => Number(re.exec(text)?.[1] ?? 0);
  const r = out.get(files[0]);
  if (s.count === "bun-text") {
    r.failed = num(/^ *(\d+) fail$/m);
    r.executed = num(/^ *(\d+) pass$/m) + r.failed;
    r.skipped = num(/^ *(\d+) (?:skip|todo)$/m);
  } else if (s.count === "unittest") {
    r.skipped = num(/^(?:OK|FAILED) \(.*?skipped=(\d+)/m);
    r.executed = num(/^Ran (\d+) tests? in/m) - r.skipped;
    r.failed = num(/^FAILED \(.*?failures=(\d+)/m) + num(/^FAILED \(.*?errors=(\d+)/m);
  } else {
    r.executed = [...text.matchAll(new RegExp(s.count, "gm"))].length;
    r.failed = [...text.matchAll(/^FAIL /gm)].length;
  }
  return out;
}

function count(name, log, junit, variant) {
  const s = steps[name];
  if (!s) return bad(`unknown step ${name}`);
  const want = variant ? s.variants?.[variant] : s.files;
  if (!want) return bad(`${name}: unknown variant ${variant}`);
  const got = results(s, log, junit);
  const total = (k) => [...got.values()].reduce((a, r) => a + r[k], 0);
  const expected = Object.values(want).reduce((a, n) => a + n, 0);
  console.log(`count ${name}${variant ? ` (${variant})` : ""}: executed ${total("executed")} of ${expected} expected in ${got.size} files, ${total("failed")} failed, ${total("skipped")} skipped`);
  for (const [f, r] of got) {
    const n = want[f];
    if (n === undefined) bad(`${name}: ran unlisted ${f}`);
    else if (r.executed < n) bad(`${name}: ${f} executed ${r.executed} of ${n} expected (${r.skipped} skipped)`);
    else if (r.executed > n) console.log(`note ${name}: ${f} executed ${r.executed}, listed ${n}: raise the count`);
  }
}

function accounted(names) {
  for (const n of Object.keys(steps)) if (!names.includes(n)) bad(`scripts/test.sh never reached listed step ${n}`);
  for (const n of names) if (!(n in steps)) bad(`step ${n} has no entry in scripts/test-manifest.json`);
}

const [mode, ...args] = process.argv.slice(2);
if (mode === "check") check();
else if (mode === "files" && steps[args[0]]) console.log(Object.keys(steps[args[0]].files).map((f) => `./${f}`).join("\n"));
else if (mode === "count") count(...args);
else if (mode === "accounted") accounted(args);
else bad(`usage: ${basename(process.argv[1])} check | files STEP | count STEP LOG [JUNIT] [VARIANT] | accounted STEP...`);
for (const e of errors) console.log(`error: ${e}`);
process.exit(errors.length ? 1 : 0);
