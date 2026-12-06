// SPDX-License-Identifier: AGPL-3.0-or-later
// Unit guards for page/hosted-loaders.mjs (C3 F4 normalization).
//   MOQ_ROOT=<frozen moq workspace at the pin> node --test page/hosted-loaders.test.mjs
// The template is taken from the PINNED plugin itself (vite-plugin-worklet.ts load(), dev mode, which
// only returns the module text), so drift between the plugin and our copy fails here.
import { test } from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { HOSTED_LOADERS, hostedLoaders, normalizedModule, pinnedTemplate } from "./hosted-loaders.mjs";

const root = process.env.MOQ_ROOT;
if (!root) throw new Error("MOQ_ROOT (frozen moq workspace) is required");
const pinJs = join(root, "js");
const PH = "/call/assets/__MJOLNIR_BUILD_ID__/";
const ids = Object.entries(HOSTED_LOADERS).map(([rel, name]) => ({ rel, name, id: `${pinJs}/${rel}?worklet`, path: `${pinJs}/${rel}` }));

const fresh = () => hostedLoaders({ pinJs, placeholder: PH });
const run = (p, code, id) => p.transform.call({}, code, id);
const all = (p) => {
  p.buildStart.call({});
  for (const e of ids) run(p, pinnedTemplate(e.name, e.path) + "\n", e.id);
};

test("the pinned plugin's own generated module equals our template, for all three", async () => {
  const { worklet } = await import(pathToFileURL(join(pinJs, "common", "vite-plugin-worklet.ts")).href);
  const plugin = worklet();
  plugin.configResolved({ command: "serve" }); // dev: load() returns the text without compiling
  for (const e of ids) {
    const got = await plugin.load.call({ addWatchFile() {} }, e.id);
    assert.equal(got, pinnedTemplate(e.name, e.path), e.rel);
  }
});

test("each exact template (with and without the pipeline's one trailing newline) normalizes to the constant target", () => {
  for (const nl of ["", "\n"]) {
    const p = fresh();
    p.buildStart.call({});
    for (const e of ids) {
      const r = run(p, pinnedTemplate(e.name, e.path) + nl, e.id);
      assert.equal(r.code, `export default async () => "${PH}${e.name}";\n`);
      assert.equal(r.code, normalizedModule(PH, e.name));
    }
    assert.doesNotThrow(() => p.buildEnd.call({}));
  }
});

test("unrelated modules pass through untouched", () => {
  const p = fresh();
  assert.equal(run(p, "export const a = 1;", `${pinJs}/publish/src/video/processor.ts`), null);
});

const DRIFT = {
  "one changed byte": (s) => s.replace("base).href", "base ).href"),
  "two trailing newlines": (s) => s + "\n\n",
  "leading newline": (s) => "\n" + s,
  "CRLF": (s) => s.replaceAll("\n", "\r\n"),
  "other hosted name": (s) => s.replace(/"[a-z-]+\.js"/, '"other.js"'),
  "spaces for the tab": (s) => s.replaceAll("\t", "  "),
  "already normalized": () => normalizedModule(PH, "capture-worker.js"),
};
for (const [label, mut] of Object.entries(DRIFT)) {
  test(`drift refused: ${label}`, () => {
    const e = ids[0];
    const p = fresh();
    p.buildStart.call({});
    assert.throws(() => run(p, mut(pinnedTemplate(e.name, e.path)), e.id), /drifted/);
  });
}

test("template of a different table entry is drift for this id", () => {
  const p = fresh();
  p.buildStart.call({});
  assert.throws(() => run(p, pinnedTemplate(ids[1].name, ids[1].path), ids[0].id), /drifted/);
});

const UNKNOWN = {
  "unlisted loader": `${pinJs}/publish/src/video/other-worker.ts?worklet`,
  "query variant": `${pinJs}/publish/src/video/capture-worker.ts?worklet&raw`,
  "suffix variant": `${pinJs}/publish/src/video/capture-worker.ts?worklet2`,
  "blob variant": `${pinJs}/publish/src/video/capture-worker.ts?worklet-blob`,
  "outside the pin": `/elsewhere/js/publish/src/video/capture-worker.ts?worklet`,
  "relative id": `publish/src/video/capture-worker.ts?worklet`,
};
for (const [label, id] of Object.entries(UNKNOWN)) {
  test(`unknown id refused, not canonicalized: ${label}`, () => {
    const p = fresh();
    p.buildStart.call({});
    assert.throws(() => run(p, pinnedTemplate("capture-worker.js", `${pinJs}/publish/src/video/capture-worker.ts`), id), /not pinned/);
  });
}

test("a missing loader fails buildEnd", () => {
  const p = fresh();
  p.buildStart.call({});
  run(p, pinnedTemplate(ids[0].name, ids[0].path), ids[0].id);
  run(p, pinnedTemplate(ids[1].name, ids[1].path), ids[1].id);
  assert.throws(() => p.buildEnd.call({}), /not normalized: watch\/src\/audio\/render-worklet\.ts/);
});

test("seen state resets per build (a second build that misses a loader fails)", () => {
  const p = fresh();
  all(p);
  assert.doesNotThrow(() => p.buildEnd.call({}));
  p.buildStart.call({});
  run(p, pinnedTemplate(ids[0].name, ids[0].path), ids[0].id);
  assert.throws(() => p.buildEnd.call({}), /not normalized/);
});

test("an earlier build error is preserved (buildEnd adds none of its own)", () => {
  const p = fresh();
  p.buildStart.call({});
  assert.doesNotThrow(() => p.buildEnd.call({}, new Error("original failure")));
});

test("the same loader transformed twice in one build is refused", () => {
  const p = fresh();
  p.buildStart.call({});
  run(p, pinnedTemplate(ids[0].name, ids[0].path), ids[0].id);
  assert.throws(() => run(p, pinnedTemplate(ids[0].name, ids[0].path), ids[0].id), /twice/);
});

test("build-only, post, and required options", () => {
  const p = fresh();
  assert.equal(p.apply, "build");
  assert.equal(p.enforce, "post");
  assert.throws(() => hostedLoaders({ pinJs: "", placeholder: PH }), /required/);
});
