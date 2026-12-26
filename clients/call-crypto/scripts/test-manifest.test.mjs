// The runner's own checks must fail when a file is unlisted, missing, skipped or not executed.
//   node --test scripts/test-manifest.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const tool = join(dirname(fileURLToPath(import.meta.url)), "test-manifest.mjs");

/** A tree with a.test.ts (2 tests) and b.test.ts (1) in one junit step. */
function tree(t, edit = {}) {
  const root = mkdtempSync(join(tmpdir(), "test-manifest-"));
  t.after(() => rmSync(root, { recursive: true }));
  const steps = { s: { count: "junit", files: { "a.test.ts": 2, "b.test.ts": 1 }, variants: { none: { "a.test.ts": 1, "b.test.ts": 1 } } }, ...edit.steps };
  const files = { "scripts/test-manifest.json": JSON.stringify({ steps }), "a.test.ts": "", "b.test.ts": "", ...edit.files };
  for (const [f, body] of Object.entries(files)) if (body !== null) (mkdirSync(dirname(join(root, f)), { recursive: true }), writeFileSync(join(root, f), body));
  const run = (...args) => {
    const r = spawnSync(process.execPath, [tool, ...args], { cwd: root, env: { ...process.env, TEST_MANIFEST_ROOT: root }, encoding: "utf8" });
    return { rc: r.status, out: r.stdout + r.stderr };
  };
  return { root, run };
}
const kase = (f, inner = "") => `<testcase name="x &gt; y" file="${f}">${inner}</testcase>`;
const junit = (...cases) => `<testsuites>${cases.join("\n")}</testsuites>`;
function counted(t, xml, ...rest) {
  const { root, run } = tree(t);
  if (xml !== null) writeFileSync(join(root, "j.xml"), xml);
  writeFileSync(join(root, "log"), "");
  return run("count", "s", join(root, "log"), join(root, "j.xml"), ...rest);
}

test("check passes when tree and manifest agree", (t) => assert.equal(tree(t).run("check").rc, 0));

test("check names an unlisted test file, by name or by the runner it imports", (t) => {
  for (const [f, body] of [["sub/new.test.mjs", ""], ["scripts/test_new.py", ""], ["sub/new.test.sh", ""], ["odd-name.ts", 'import { test } from "node:test";\n']]) {
    const r = tree(t, { files: { [f]: body } }).run("check");
    assert.equal(r.rc, 1, f);
    assert.match(r.out, new RegExp(`no step runs ${f}`));
  }
});

test("check ignores installed and generated trees", (t) => {
  assert.equal(tree(t, { files: { "node_modules/p/x.test.ts": "", "lowered/x.test.ts": "" } }).run("check").rc, 0);
});

test("check names a listed file that is missing", (t) => {
  const r = tree(t, { files: { "b.test.ts": null } }).run("check");
  assert.equal(r.rc, 1);
  assert.match(r.out, /listed file missing: b\.test\.ts/);
});

test("count passes on the exact count, and on more with a note", (t) => {
  const two = [kase("a.test.ts"), `<testcase name="z" file="./a.test.ts" />`];
  assert.equal(counted(t, junit(...two, kase("b.test.ts"))).rc, 0);
  const more = counted(t, junit(...two, kase("b.test.ts"), kase("b.test.ts")));
  assert.equal(more.rc, 0);
  assert.match(more.out, /raise the count/);
});

test("count fails when one file is short although the total is met", (t) => {
  const r = counted(t, junit(kase("a.test.ts"), kase("a.test.ts"), kase("a.test.ts")));
  assert.equal(r.rc, 1);
  assert.match(r.out, /b\.test\.ts executed 0 of 1/);
});

test("count does not count a skipped test, and counts a failed one", (t) => {
  assert.equal(counted(t, junit(kase("a.test.ts"), kase("a.test.ts", '<skipped type="skipped"/>'), kase("b.test.ts"))).rc, 1);
  const r = counted(t, junit(kase("a.test.ts"), kase("a.test.ts", "<failure/>"), kase("b.test.ts")));
  assert.equal(r.rc, 0);
  assert.match(r.out, /1 failed/);
});

test("count fails when the runner wrote no result, or ran an unlisted file", (t) => {
  assert.equal(counted(t, null).rc, 1);
  assert.equal(counted(t, junit(kase("a.test.ts"), kase("a.test.ts"), kase("b.test.ts"), kase("c.test.ts"))).rc, 1);
});

test("count uses a named variant and refuses an unknown one", (t) => {
  const xml = junit(kase("a.test.ts"), kase("b.test.ts"));
  assert.equal(counted(t, xml).rc, 1);
  assert.equal(counted(t, xml, "none").rc, 0);
  assert.equal(counted(t, xml, "other").rc, 1);
});

test("count reads bun, unittest and line-based output", (t) => {
  const one = (count, text, n) => {
    const { root, run } = tree(t, { steps: { x: { count, files: { "a.test.ts": n } } } });
    writeFileSync(join(root, "log"), text);
    return run("count", "x", join(root, "log")).rc;
  };
  assert.equal(one("bun-text", " 5 pass\n 1 skip\n 0 fail\n", 5), 0);
  assert.equal(one("bun-text", " 4 pass\n 1 skip\n 0 fail\n", 5), 1);
  assert.equal(one("unittest", "Ran 4 tests in 1s\n\nOK\n", 4), 0);
  assert.equal(one("unittest", "Ran 4 tests in 1s\n\nOK (skipped=1)\n", 4), 1);
  assert.equal(one("^PASS ", "PASS a\nPASS b\n", 2), 0);
  assert.equal(one("^PASS ", "PASS a\nFAIL b\n", 2), 1);
});

test("accounted fails for a listed step never reached, and for an unlisted step", (t) => {
  const { run } = tree(t);
  assert.equal(run("accounted", "s").rc, 0);
  assert.equal(run("accounted").rc, 1);
  assert.equal(run("accounted", "s", "extra").rc, 1);
});
