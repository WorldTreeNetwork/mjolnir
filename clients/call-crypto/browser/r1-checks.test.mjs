// SPDX-License-Identifier: AGPL-3.0-or-later
// Predicates and coverage matrix of the C3 R1 harness. Every counterexample in
// openspec/changes/add-call-e2ee/reviews/2026-12-26-c3-r1-harness-review.md that used to PASS (or
// be a harmless NOTE) is here as an input that must now FAIL. No browser.
//   node --test browser/r1-checks.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import * as C from "./r1-checks.mjs";

const BUILD = "6f148e2777fde335c73b";
const ORIGIN = "https://call.example.test:18443";
const PROXY = "https://call.example.test:18444";
const RELAY = "https://relay.example.test:4443";
const sha = (c) => c.repeat(64);
const MANIFEST = {
  build_id: BUILD,
  assets: [
    { name: "index.js", role: "entry", sha256: sha("1") },
    { name: "app-abc.js", role: "chunk", sha256: sha("2") },
    { name: "style.css", role: "css", sha256: sha("3") },
    { name: "capture-worker.js", role: "worklet", sha256: sha("a") },
    { name: "capture-worklet.js", role: "worklet", sha256: sha("b") },
    { name: "render-worklet.js", role: "worklet", sha256: sha("c") },
  ],
};
const T = C.hostedTargets(PROXY, MANIFEST);
const D = C.hostedTargets(ORIGIN, MANIFEST);
const asset = (n) => `/call/assets/${BUILD}/${n}`;

// ── builders: a healthy instance of each shape, altered by each case ─────────────────────────
const mod = (n, over = {}, base = PROXY) => ({ raw: asset(n), base: `${base}/call`, state: "resolved", error: null, ...over });
const rejected = (n, over = {}) => mod(n, { state: "rejected", error: "AbortError: The operation was aborted. ", ...over });
const node = (name, over = {}) => ({ name, ok: true, messages: 50, error: null, ...over });
const worker = (over = {}, base = PROXY) => ({ raw: asset("capture-worker.js"), base: `${base}/call`, opts: null, ok: true, types: { ready: 1 }, supported: false, errors: [], error: null, ...over });
const hooks = (over = {}) => ({ installed: { addModule: true, node: true, worker: true, csp: true }, addModule: [], nodes: [], workers: [], csp: [], ...over });
const page = (who, h, over = {}) => ({ who, settled: { timedOut: false }, state: "connected", video: "video_live", audio: "audio_live", read: { status: "present", page: `${PROXY}/call`, hooks: hooks(h) }, ...over });
const healthy = (who, base = PROXY, withWorker = true) => page(who, { addModule: [mod("capture-worklet.js", {}, base), mod("render-worklet.js", {}, base)], nodes: [node("capture"), node("render")], workers: withWorker ? [worker({}, base)] : [] });
const ok200 = (n) => ({ status: 200, type: "text/javascript; charset=utf-8", sha256: T[n].sha256 });
const hit = (n, over = {}) => ({ path: asset(n), status: 200, altered: false, upstream: ok200(n), ...over });
const altered = (n, status = 404) => hit(n, { status, altered: true });
const shell = (over = {}) => ({ path: "/call", status: 200, altered: false, csp: "POLICY", upstream: { status: 200, type: "text/html", sha256: sha("9") }, ...over });
const narrowed = shell({ altered: true, policyApplied: true, csp: "NARROWED" });
const done = (value) => ({ value, timedOut: false });
const late = (value) => ({ value, timedOut: true });

const NEG = { targets: T, manifest: MANIFEST, observedMs: C.LIMITS.observeMs };
const workerNeg = (over = {}, pageOver = {}, hookOver = {}) => ({
  ...NEG, file: "capture-worker.js", kind: "404", expectPages: ["host"], seen: [shell(), altered("capture-worker.js")],
  pages: [page("host", { workers: [worker({ types: {}, supported: null, errors: ["error"] })], ...hookOver }, { video: "video_unavailable", ...pageOver })], ...over,
});
const captureNeg = (over = {}, pageOver = {}, hookOver = {}) => ({
  ...NEG, file: "capture-worklet.js", kind: "404", expectPages: ["host"], seen: [shell(), altered("capture-worklet.js")],
  pages: [page("host", { addModule: [rejected("capture-worklet.js")], ...hookOver }, { audio: "audio_idle", ...pageOver })], ...over,
});
const renderPage = (who, hookOver = {}, over = {}) => page(who, { addModule: [mod("capture-worklet.js"), rejected("render-worklet.js")], nodes: [node("capture")], ...hookOver }, over);
const renderNeg = (over = {}) => ({ ...NEG, file: "render-worklet.js", kind: "404", expectPages: ["host", "guest"], seen: [shell(), hit("capture-worklet.js"), altered("render-worklet.js")], pages: [renderPage("host"), renderPage("guest")], ...over });
const workerCsp = (over = {}, hookOver = {}) => workerNeg({ kind: "csp", directive: "worker-src", seen: [narrowed], ...over }, {}, { csp: [{ directive: "worker-src", blocked: T["capture-worker.js"].url }], ...hookOver });

const passes = (r) => assert.equal(r.ok, true, JSON.stringify(r.problems ?? r));
const fails = (r, why) => {
  assert.equal(r.ok, false, `expected FAIL, got ${JSON.stringify(r)}`);
  if (why) assert.match(r.problems.join("\n"), why);
};

// ── finding 1: missing evidence and missing cases ────────────────────────────────────────────

test("a browser with no worker is null, and null fails the cell only where the matrix requires it", () => {
  const r = C.checkWorkerReady(healthy("host", ORIGIN, false), D);
  assert.equal(r.ok, null);
  passes(C.checkWorkerReady(healthy("host", ORIGIN), D));
  const recs = [{ cell: "P1:host:worker-ready", ok: null }];
  assert.ok(C.summarize("firefox", "acceptance", recs).fail.includes("P1:host:worker-ready"));
  const c = C.summarize("chromium", "acceptance", recs);
  assert.ok(c.open.includes("P1:host:worker-ready") && !c.fail.includes("P1:host:worker-ready"));
});

test("null, absent, errored, malformed and half-installed hooks fail every predicate that reads them", () => {
  const bad = [
    ["null read", null, /never read/],
    ["evaluation failed", { status: "error", error: "Execution context was destroyed" }, /unreadable: Execution context/],
    ["absent", { status: "absent", page: `${PROXY}/call` }, /not installed/],
    ["null hooks", { status: "present", hooks: null }, /malformed/],
    ["missing list", { status: "present", hooks: { ...hooks(), workers: undefined } }, /malformed/],
    ["Worker wrapper missing", { status: "present", hooks: hooks({ installed: { addModule: true, node: true, worker: false, csp: true } }) }, /worker hook did not install/],
  ];
  for (const [what, read, why] of bad) {
    const p = { ...healthy("host"), read };
    for (const r of [C.checkHooks(p), C.checkUrls(p, T, []), C.checkModule(p, "capture-worklet.js", T), C.checkNode(p, "capture"), C.checkProcess(p, "capture"), C.checkWorkerReady(p, T), C.checkWorkerFrames(p, T), C.checkCspEvents(p), C.checkExecution(p, C.EXPECTED_FILES.firefox, T), C.checkNegative(workerNeg({ pages: [{ ...p, video: "video_unavailable" }] })), C.checkNegative(captureNeg({ pages: [{ ...p, audio: "audio_idle" }] }))]) {
      assert.equal(r.ok, false, `${what}: ${JSON.stringify(r)}`);
      assert.match(r.problems.join("\n"), why, what);
    }
  }
});

test("empty lists are never a pass for a cell that needs something to have happened", () => {
  const p = page("host", {});
  fails(C.checkUrls(p, T, C.EXPECTED_FILES.chromium), /no load of/);
  fails(C.checkModule(p, "render-worklet.js", T), /never called/);
  fails(C.checkNode(p, "render"), /no AudioWorkletNode/);
  fails(C.checkProcess(p, "render"), /posted nothing/);
  fails(C.checkDestinations({ requests: [], origin: ORIGIN, relayOrigin: RELAY, manifest: MANIFEST }), /no request was observed/);
  fails(C.checkConsole({ messages: [], counts: {} }), /silence is not evidence/);
  fails(C.checkEngineNodes("host", undefined));
});

test("only a normal relay connection satisfies the relay cell", () => {
  passes(C.checkRelayTrust({ relay: "normal", hostState: done("connected") }));
  for (const relay of ["BYPASS", "PREF", null]) fails(C.checkRelayTrust({ relay, hostState: done("connected") }), /wanted normal/);
  fails(C.checkRelayTrust({ relay: "normal", hostState: late("connecting") }), /timed out/);
});

test("worker frames are required as soon as a worker reports support", () => {
  const w = (over) => page("host", { workers: [worker(over)] });
  assert.equal(C.checkWorkerFrames(w({ supported: false }), T).ok, null);
  fails(C.checkWorkerFrames(w({ supported: true }), T), /posted no frame/);
  passes(C.checkWorkerFrames(w({ supported: true, types: { ready: 1, frame: 3 } }), T));
  fails(C.checkWorkerFrames(w({ supported: null, types: {} }), T), /never reported/);
});

// ── finding 2: exact URLs ────────────────────────────────────────────────────────────────────

const STRAYS = {
  "a second URL with the same basename": { raw: "/another/render-worklet.js" },
  "the same path on another origin": { raw: `https://evil.example.test${asset("render-worklet.js")}` },
  "the same path on another port": { raw: `${ORIGIN}${asset("render-worklet.js")}` },
  "another build id": { raw: "/call/assets/0000000000000000/render-worklet.js" },
  "a query": { raw: `${asset("render-worklet.js")}?worklet-blob` },
  "a fragment": { raw: `${asset("render-worklet.js")}#x` },
  "a blob URL": { raw: `blob:${PROXY}/7b0a1c52-6a5e-4b54-9d0e-000000000000` },
  "a data URL": { raw: "data:text/javascript,registerProcessor()" },
  "another hosted file through the wrong API": { raw: asset("capture-worker.js") },
  "an unparseable URL": { raw: "https://" },
};
test("any module or worker load that is not an exact expected URL fails, positive and negative", () => {
  passes(C.checkUrls(healthy("host"), T, C.EXPECTED_FILES.firefox));
  passes(C.checkNegative(renderNeg()));
  for (const [what, over] of Object.entries(STRAYS)) {
    const extra = rejected("render-worklet.js", over);
    const p = healthy("host");
    p.read.hooks.addModule.push(extra);
    const r = C.checkUrls(p, T, C.EXPECTED_FILES.firefox);
    assert.equal(r.ok, false, what);
    assert.match(r.problems.join(), /unexpected URL/, what);
    // The review's counterexample: two rejected loads, one real and one elsewhere, on either page.
    for (const who of ["host", "guest"]) {
      const c = renderNeg();
      c.pages.find((x) => x.who === who).read.hooks.addModule.push(extra);
      fails(C.checkNegative(c), /unexpected URL/);
    }
    // ... and in both CSP cases, which used to compute no such list at all.
    const w = workerCsp();
    w.pages[0].read.hooks.addModule.push(extra);
    fails(C.checkNegative(w), /unexpected URL/);
    const s = captureNeg({ kind: "csp", directive: "script-src", seen: [narrowed] });
    s.pages[0].read.hooks.addModule.push(extra);
    fails(C.checkNegative(s), /unexpected URL/);
  }
  const p = healthy("host");
  p.read.hooks.workers.push(worker({ raw: asset("capture-worklet.js") }));
  fails(C.checkUrls(p, T, C.EXPECTED_FILES.firefox), /Worker\(/);
});

test("a fallback seen only by the proxy fails too, whatever its basename", () => {
  for (const path of ["/another/render-worklet.js", `${asset("render-worklet.js")}?v=2`, "/call/assets/x/fallback.js"])
    fails(C.checkNegative(renderNeg({ seen: [shell(), altered("render-worklet.js"), { path, status: 404, altered: false, upstream: null }] })), /unexpected request/);
});

test("the proxy must alter the exact target and nothing else", () => {
  fails(C.checkNegative(renderNeg({ seen: [shell(), altered("render-worklet.js"), altered("capture-worklet.js")] })), /altered .*capture-worklet/);
  fails(C.checkNegative(renderNeg({ seen: [shell(), hit("render-worklet.js")] })), /was not altered/);
  fails(C.checkNegative(renderNeg({ seen: [shell()] })), /no request for/);
});

test("both parties are read: a missing or silent guest fails a two-party negative", () => {
  fails(C.checkNegative(renderNeg({ pages: [renderPage("host")] })), /guest: this page never opened/);
  fails(C.checkNegative(renderNeg({ pages: [renderPage("host"), renderPage("guest", { addModule: [mod("capture-worklet.js")] })] })), /guest: no load of/);
  fails(C.checkNegative(renderNeg({ pages: [renderPage("host"), { ...renderPage("guest"), read: { status: "error", error: "closed" } }] })), /guest: hooks unreadable/);
});

test("delivery needs the engine's full set, loaded from the exact URL by both pages", () => {
  const got = (n, over = {}) => ({ url: D[n].url, status: 200, type: "text/javascript; charset=utf-8", sha256: D[n].sha256, ...over });
  const files = C.EXPECTED_FILES.firefox;
  const pages = [healthy("host", ORIGIN), healthy("guest", ORIGIN)];
  const delivered = Object.fromEntries(files.map((f) => [f, got(f)]));
  passes(C.checkDelivery({ pages, files, targets: D, delivered }));
  // relay-public/r1-firefox.json passed with two of three.
  fails(C.checkDelivery({ pages, files, targets: D, delivered: { ...delivered, "render-worklet.js": undefined } }), /not fetched/);
  fails(C.checkDelivery({ pages: [pages[0], healthy("guest", ORIGIN, false)], files, targets: D, delivered }), /guest: never loaded/);
  for (const over of [{ status: 404 }, { type: "text/plain" }, { sha256: sha("0") }, { url: T["capture-worker.js"].url }])
    fails(C.checkDelivery({ pages, files, targets: D, delivered: { ...delivered, "capture-worker.js": got("capture-worker.js", over) } }));
  fails(C.checkDelivery({ pages, files: [], targets: D, delivered: {} }));
});

test("request destinations: both pages observed, exact files, no blob or data bypass", () => {
  const base = [{ who: "host", url: `${ORIGIN}/call`, type: "document" }, { who: "guest", url: `${ORIGIN}/call`, type: "document" }];
  const run = (...extra) => C.checkDestinations({ requests: [...base, ...extra], origin: ORIGIN, relayOrigin: RELAY, manifest: MANIFEST });
  passes(run({ who: "host", url: `${RELAY}/?jwt=x`, type: "other" }, { who: "host", url: `blob:${ORIGIN}/1`, type: "media" }, { who: "host", url: `${ORIGIN}/favicon.ico`, type: "other" }));
  fails(C.checkDestinations({ requests: base.slice(0, 1), origin: ORIGIN, relayOrigin: RELAY, manifest: MANIFEST }), /guest: no request/);
  for (const url of [`blob:${ORIGIN}/1`, "data:text/javascript,1", "https://evil.example.test/x.js", `${ORIGIN}/elsewhere/render-worklet.js`, `${ORIGIN}${asset("index.js")}?x=1`, "https://relay.example.test:4443.evil.test/", "not a url"])
    fails(run({ who: "host", url, type: "script" }));
  const r = run({ who: "host", url: "https://evil.example.test/?jwt=SECRET#k=SECRET", type: "fetch" });
  assert.doesNotMatch(JSON.stringify(r), /SECRET/);
});

// ── finding 3: timeouts, missing errors, stale states ────────────────────────────────────────

test("the review's worker counterexample: one proxy hit, null hooks and video_starting", () => {
  passes(C.checkNegative(workerNeg()));
  fails(C.checkNegative(workerNeg({ pages: [{ who: "host", read: null, state: "connected", video: "video_starting", settled: { timedOut: true } }] })), /never read/);
  fails(C.checkNegative(workerNeg({}, { video: "video_starting" })), /video is "video_starting"/);
  fails(C.checkNegative(workerNeg({}, { video: "video_live" })));
  fails(C.checkNegative(workerNeg({}, { video: null })), /video is null/);
  fails(C.checkNegative(workerNeg({}, { settled: { timedOut: true, value: "video_starting" } })), /not reached in time/);
  fails(C.checkNegative(workerNeg({}, { settled: undefined })), /not reached in time/);
});

test("a worker negative needs an attempt and an explicit error", () => {
  const w = (over) => workerNeg({}, {}, { workers: [worker({ types: {}, supported: null, errors: ["error"], ...over })] });
  fails(C.checkNegative(w({ errors: [] })), /reported no error/);
  fails(C.checkNegative(w({ types: { ready: 1 } })), /posted ready/);
  passes(C.checkNegative(w({ ok: false, errors: [], error: "SecurityError: refused" })));
  fails(C.checkNegative(workerNeg({}, {}, { workers: [] })), /no load of/); // it was requested, but no hook saw who asked
});

test("a worklet negative needs a rejection with its error, no node, and a readable page", () => {
  passes(C.checkNegative(captureNeg()));
  const m = (...addModule) => captureNeg({}, {}, { addModule });
  fails(C.checkNegative(m()), /no load of/);
  fails(C.checkNegative(m(rejected("capture-worklet.js", { state: "pending", error: null }))), /is pending/);
  fails(C.checkNegative(m(rejected("capture-worklet.js", { error: null }))), /with no error/);
  fails(C.checkNegative(m(rejected("capture-worklet.js"), mod("capture-worklet.js"))), /is resolved/);
  fails(C.checkNegative(captureNeg({}, {}, { nodes: [node("capture")] })), /node was constructed/);
  fails(C.checkNegative(captureNeg({}, { audio: "audio_live" })), /audio is live/);
  fails(C.checkNegative(captureNeg({}, { audio: null })), /unreadable/);
  fails(C.checkNegative(captureNeg({}, { state: null })), /page state is null/);
  fails(C.checkNegative(captureNeg({}, { state: "reconnect_failed" })), /page state/);
});

test("the observation window is part of every negative", () => {
  for (const observedMs of [undefined, 0, C.LIMITS.observeMs - 1]) for (const c of [workerNeg(), captureNeg(), renderNeg(), workerCsp()]) fails(C.checkNegative({ ...c, observedMs }), /after the terminal state/);
});

test("the alteration counts only over a good upstream answer", () => {
  for (const upstream of [{ ...ok200("capture-worklet.js"), status: 502 }, { ...ok200("capture-worklet.js"), sha256: sha("0") }, { ...ok200("capture-worklet.js"), type: "text/plain" }, null])
    fails(C.checkNegative(captureNeg({ kind: "wrong-type", seen: [shell(), hit("capture-worklet.js", { altered: true, upstream })] })), /upstream/);
  passes(C.checkNegative(captureNeg({ kind: "wrong-type", seen: [shell(), altered("capture-worklet.js", 200)] })));
});

test("an unexercised worker negative is null only on a page that captured without a worker", () => {
  const idle = (over) => workerNeg({ seen: [shell()] }, { video: "video_live", ...over }, { workers: [] });
  assert.equal(C.checkNegative(idle()).ok, null);
  fails(C.checkNegative(idle({ video: "video_starting" })), /not capturing without one/);
  fails(C.checkNegative(idle({ state: "reconnect_failed" })));
  // The forced probe constructs the worker itself, so it has no such excuse.
  fails(C.checkNegative({ ...idle({ state: "invite_needed" }), forced: true }), /no load of/);
});

test("waits report what they last saw and never pass after a timeout", () => {
  assert.deepEqual(C.waitProblems("x", done("a"), "a"), []);
  assert.match(C.waitProblems("x", late("a"), "a")[0], /timed out/);
  assert.match(C.waitProblems("x", null, "a")[0], /never sampled/);
  assert.match(C.waitProblems("x", { value: "a" }, "a")[0], /timed out/);
});

// ── finding 4: CSP ───────────────────────────────────────────────────────────────────────────

test("worker-src: the violation must name the exact worker, and an unrelated one is not evidence", () => {
  passes(C.checkNegative(workerCsp()));
  // The review's counterexample: an unrelated worker-src violation and an empty worker list.
  const unrelated = [{ directive: "worker-src", blocked: `${PROXY}/other.js` }];
  fails(C.checkNegative(workerCsp({}, { workers: [], csp: unrelated })), /unrelated violation/);
  fails(C.checkNegative(workerCsp({}, { csp: unrelated })), /no worker-src violation names/);
  fails(C.checkNegative(workerCsp({}, { csp: [] })), /no worker-src violation names/);
  fails(C.checkNegative(workerCsp({}, { csp: [{ directive: "script-src", blocked: T["capture-worker.js"].url }] })));
  fails(C.checkNegative(workerCsp({ seen: [narrowed, hit("capture-worker.js")] })), /was requested/);
  fails(C.checkNegative(workerCsp({ seen: [shell()] })), /not applied/);
  fails(C.checkNegative(workerCsp({ seen: [] })), /not applied/);
});

test("narrowed script-src: capture alone, and render with capture running on both sides", () => {
  passes(C.checkNegative(captureNeg({ kind: "csp", directive: "script-src", seen: [narrowed] }))); // Chromium reports nothing
  const reported = { csp: [{ directive: "script-src-elem", blocked: T["capture-worklet.js"].url }] };
  passes(C.checkNegative(captureNeg({ kind: "csp", directive: "script-src", seen: [narrowed] }, {}, reported))); // Firefox
  fails(C.checkNegative(captureNeg({ kind: "csp", directive: "script-src", seen: [narrowed] }, {}, { csp: [{ directive: "script-src-elem", blocked: `${PROXY}${asset("index.js")}` }] })), /unrelated/);
  const r = (over = {}) => renderNeg({ kind: "csp", directive: "script-src", seen: [narrowed, hit("capture-worklet.js")], ...over });
  passes(C.checkNegative(r()));
  fails(C.checkNegative(r({ seen: [narrowed, hit("capture-worklet.js"), hit("render-worklet.js")] })), /was requested/);
  // If capture was refused as well, the case does not isolate render.
  fails(C.checkNegative(r({ pages: [renderPage("host"), renderPage("guest", { addModule: [rejected("capture-worklet.js"), rejected("render-worklet.js")], nodes: [] })] })), /guest/);
});

test("the control requires the exact requests, an unaltered policy and execution on both sides", () => {
  const files = C.EXPECTED_FILES.firefox;
  const seen = [shell(), ...files.map((f) => hit(f))];
  const run = (over) => C.checkControlRequests({ seen, files, targets: T, manifest: MANIFEST, expected: "POLICY", ...over });
  passes(run());
  fails(run({ seen: [] }), /never crossed/);
  fails(run({ seen: seen.slice(0, -1) }), /render-worklet.js: no request/);
  fails(run({ expected: "OTHER" }), /policy/);
  fails(run({ seen: [...seen, { path: "/another/render-worklet.js", status: 404, altered: false }] }), /unexpected request/);
  fails(run({ seen: [shell(), ...files.map((f) => altered(f, 200))] }), /altered in the control/);
  passes(C.checkExecution(healthy("guest"), files, T));
  passes(C.checkExecution(healthy("guest", PROXY, false), C.EXPECTED_FILES.chromium, T));
  fails(C.checkExecution(healthy("guest", PROXY, false), files, T), /guest/);
  const quiet = healthy("guest");
  quiet.read.hooks.nodes[1].messages = 0;
  fails(C.checkExecution(quiet, files, T), /"render" posted nothing/);
});

test("one console matcher, on the real Firefox text, in both directions", () => {
  const evidence = JSON.parse(fs.readFileSync(new URL("../logs/c3-runtime/2026-12-15-r1-pass/r1-firefox.json", import.meta.url), "utf8"));
  const real = evidence.results.find((r) => r.pass === "N:csp:script-src-excludes-worklets" && r.console).console[0];
  assert.match(real, /Content-Security-Policy/); // hyphenated: the old positive check could not see it
  assert.equal(/content security policy|csp/i.test(real), false);
  assert.equal(C.isCspConsole(real), true);
  assert.equal(C.isCspConsole("Refused to create a worker from 'x' because it violates the following Content Security Policy directive: \"worker-src 'none'\"."), true);
  for (const c of evidence.trust.attempts[0].console) assert.equal(C.isCspConsole(c.text), false, c.text);
  const counts = { host: 4, guest: 4 };
  passes(C.checkConsole({ messages: [{ who: "host", text: "Using MediaStreamTrackProcessor polyfill" }], counts }));
  fails(C.checkConsole({ messages: [{ who: "host", text: real }], counts }), /Content-Security-Policy/);
  fails(C.checkConsole({ messages: [], counts: { host: 4 } }), /guest/);
  passes(C.checkConsoleSensitivity({ messages: [{ text: real }], base: PROXY }));
  assert.equal(C.checkConsoleSensitivity({ messages: [], base: PROXY }).ok, null);
});

test("the served CSP is compared whole with the header policy file", () => {
  const spec = JSON.parse(fs.readFileSync(new URL("../page/security-headers.json", import.meta.url), "utf8"));
  const expected = C.expectedCsp(spec, [RELAY]);
  assert.match(expected, /worker-src 'self'.*connect-src https:\/\/relay\.example\.test:4443;/);
  passes(C.checkServedCsp({ served: expected, expected, browser: { host: expected, guest: null } }));
  fails(C.checkServedCsp({ served: undefined, expected }));
  fails(C.checkServedCsp({ served: expected.replace("worker-src 'self'", "worker-src 'self' blob:"), expected }));
  fails(C.checkServedCsp({ served: expected, expected, browser: { guest: "default-src *" } }), /guest: the browser received/);
  assert.throws(() => C.expectedCsp(spec, []));
  assert.throws(() => C.expectedCsp({}, [RELAY]));
});

// ── finding 5: the uninstrumented pass and ingress counters ──────────────────────────────────

test("an evaluation failure is not an absent hook", () => {
  const url = `${ORIGIN}/call`;
  passes(C.checkAbsent({ who: "guest", read: { status: "absent", page: url } }, url));
  fails(C.checkAbsent({ who: "guest", read: { status: "error", error: "Target closed" } }, url), /evaluation failed/);
  fails(C.checkAbsent({ who: "guest", read: null }, url), /never evaluated/);
  fails(C.checkAbsent({ who: "guest" }, url), /never evaluated/);
  fails(C.checkAbsent({ who: "guest", read: { status: "present", hooks: hooks() } }, url), /is present/);
  fails(C.checkAbsent({ who: "guest", read: { status: "absent", page: "about:blank" } }, url), /not https/);
});

const live = () => ({ state: done("connected"), video: done("video_live"), audio: done("audio_live"), codec: "avc1.42E01E" });
const dom = (over = {}) => ({ loaded: done("invite_needed"), ownerReady: done("owner_ready"), guestReady: done("guest_ready"), host: live(), guest: live(), ...over });
test("two equally failed passes do not agree", () => {
  passes(C.checkAgreement(dom(), dom()));
  const broken = () => dom({ guest: { ...live(), audio: late("audio_idle") } });
  fails(C.checkAgreement(broken(), broken()), /uninstrumented guest audio: timed out/);
  fails(C.checkAgreement(dom({ guest: null }), dom({ guest: null })), /never sampled/);
  fails(C.checkAgreement(dom(), dom({ host: { ...live(), codec: "avc1.640028" } })), /codec/);
  fails(C.checkCapture(dom({ host: { ...live(), video: late("video_live") } })), /timed out/);
});

test("ingress needs growth across two samples, not one threshold", () => {
  const v = (a, b, over = {}) => ({ first: done(a), second: b, ms: C.LIMITS.growMs, ...over });
  const run = (host, guest = v("20", "120")) => C.checkIngress({ host, guest });
  passes(run(v("25", "130")));
  fails(run(v("25", "25")), /25 → 25/);
  fails(run(v("25", "3")));
  fails(run(v("25", null)), /unreadable/);
  fails(run(v("25", "")), /unreadable/);
  fails(run(v("25", "130", { ms: 10 })), /apart/);
  fails(run({ ...v("9", "130"), first: late("9") }), /timed out/);
  fails(run(undefined), /never sampled/);
  fails(C.checkIngress(undefined));
});

// ── the forced probe ─────────────────────────────────────────────────────────────────────────

test("the probe passes only on the worker's own ready message from the exact URL, and says it is forced", () => {
  const p = (w = {}, over = {}) => page("host", { workers: [worker(w, ORIGIN)] }, { state: "invite_needed", ...over });
  const probe = (first = { type: "ready", supported: false }, over = {}) => ({ constructed: true, first, error: null, frames: { received: 0, error: null }, ...over });
  const run = (over = {}) => C.checkProbeReady({ page: p(), targets: D, probe: probe(), observedMs: C.LIMITS.observeMs, ...over });
  passes(run());
  assert.equal(run().forced, true);
  assert.match(run().scope, /does not show that the page selects it/);
  fails(run({ probe: probe({ type: "timeout" }) }), /wanted ready/);
  fails(run({ probe: probe({ type: "error", message: "x" }) }), /wanted ready/);
  fails(run({ probe: undefined }), /wanted ready/);
  fails(run({ page: p({ opts: { type: "module" } }) }), /options/);
  fails(run({ page: p({ raw: `blob:${ORIGIN}/1` }) }), /unexpected URL/);
  fails(run({ page: page("host", {}, { state: "invite_needed" }) }), /0 workers/);
  fails(run({ page: p({}, { state: null }) }), /page state/);
  assert.equal(C.checkProbeFrames({ probe: probe() }).ok, null);
  fails(C.checkProbeFrames({ probe: probe({ type: "ready", supported: true }, { frames: { received: 0, error: "DataCloneError: no transfer" } }) }), /DataCloneError/);
  passes(C.checkProbeFrames({ probe: probe({ type: "ready", supported: true }, { frames: { received: 5 } }) }));
  fails(C.checkProbeFrames({ probe: undefined }), /never reported/);
});

test("the probe's negatives use the page's own predicate, with no page media state", () => {
  const forced = (c) => ({ ...c, forced: true, pages: [{ ...c.pages[0], state: "invite_needed", video: null, audio: null }] });
  passes(C.checkNegative(forced(workerNeg())));
  passes(C.checkNegative(forced(workerCsp())));
  fails(C.checkNegative(forced(workerNeg({}, {}, { workers: [worker({ types: {}, errors: [] })] }))), /no error/);
  fails(C.checkNegative(forced(workerCsp({}, { csp: [] }))), /violation names/);
});

// ── matrix, summary, verdict ─────────────────────────────────────────────────────────────────

const complete = (browser) => Object.entries(C.matrix()).filter(([, l]) => l[browser] === "required").map(([cell]) => ({ cell, ok: true }));
const output = (browser, over = {}) => ({ browser, mode: "acceptance", build: BUILD, results: complete(browser), ...over });
const both = { chromium: output("chromium"), firefox: output("firefox") };
const run = (over = {}) => C.verdict({ mode: "acceptance", requested: C.BROWSERS, outputs: both, infraRc: 0, ...over });

test("every cell names a level for both browsers, and every open cell a reason", () => {
  for (const [cell, levels] of Object.entries(C.matrix())) for (const b of C.BROWSERS) assert.ok(levels[b] === "required" || (typeof levels[b]?.open === "string" && levels[b].open.length > 10), `${cell}/${b}`);
});

test("each required cell fails acceptance when missing, null or false, and none can be dropped", () => {
  for (const b of C.BROWSERS) {
    const all = complete(b);
    assert.deepEqual(C.summarize(b, "acceptance", all).fail, []);
    for (const { cell } of all) {
      const rest = all.filter((r) => r.cell !== cell);
      for (const recs of [rest, [...rest, { cell, ok: null }], [...rest, { cell, ok: false }], [...rest, { cell, ok: true }, { cell, ok: null }]]) assert.deepEqual(C.summarize(b, "acceptance", recs).fail, [cell], `${b}/${cell}`);
      assert.deepEqual(C.summarize(b, "diagnostic", rest).fail, []);
      assert.deepEqual(C.summarize(b, "diagnostic", rest).unmet, [cell]);
      assert.deepEqual(C.summarize(b, "diagnostic", [...rest, { cell, ok: false }]).fail, [cell]);
    }
  }
});

test("open cells are never passes; conditional ones become real cells when exercised", () => {
  const all = complete("chromium");
  const s = C.summarize("chromium", "acceptance", [...all, { cell: "P2:render-attached", ok: true }]);
  assert.ok(s.open.includes("P2:render-attached"));
  assert.equal(s.pass, all.length);
  const f = "PROBE:capture-worker:frames";
  assert.ok(!C.summarize("chromium", "acceptance", [...all, { cell: f, ok: true }]).open.includes(f));
  assert.deepEqual(C.summarize("chromium", "acceptance", [...all, { cell: f, ok: false }]).fail, [f]);
});

test("a misspelt cell or an unlabelled failure cannot disappear", () => {
  const s = C.summarize("firefox", "acceptance", [...complete("firefox"), { cell: "P1:hots:hooks", ok: true }, { name: "stray", ok: false }]);
  assert.deepEqual(s.fail, ["unknown cell P1:hots:hooks", "stray"]);
});

test("verdict: acceptance needs both browsers, the mode, one build and a clean stack", () => {
  const good = run();
  assert.equal(good.exit, 0);
  assert.match(good.line, /ACCEPTANCE RUN: REQUIRED CELLS PASS/);
  assert.match(good.line, /OPEN=\d+ \(not passed\): .*chromium\/P2:render-attached/);
  const subset = run({ requested: ["chromium"], outputs: { chromium: both.chromium } });
  assert.equal(subset.exit, 4);
  assert.match(subset.line, /INCOMPLETE.*not run: firefox/);
  assert.doesNotMatch(subset.line, /CELLS PASS/);
  assert.equal(run({ requested: [] , outputs: {} }).status, "INCOMPLETE");
  assert.equal(run({ requested: [] , outputs: {} }).exit, 4);
  for (const bad of [
    { infraRc: 1 },
    { outputs: { chromium: both.chromium } },
    { outputs: { ...both, firefox: output("firefox", { mode: "diagnostic" }) } },
    { outputs: { ...both, firefox: both.chromium } },
    { outputs: { ...both, firefox: output("firefox", { build: "0".repeat(20) }) } },
    { outputs: { ...both, firefox: output("firefox", { results: complete("firefox").slice(1) }) } },
  ]) {
    assert.equal(run(bad).exit, 1, JSON.stringify(Object.keys(bad)));
    assert.match(run(bad).line, /ACCEPTANCE RUN: FAIL/);
  }
});

test("diagnostic mode never prints an acceptance result", () => {
  const outputs = Object.fromEntries(C.BROWSERS.map((b) => [b, output(b, { mode: "diagnostic" })]));
  for (const requested of [C.BROWSERS, ["firefox"]]) {
    const v = run({ mode: "diagnostic", requested, outputs });
    assert.equal(v.status, "DIAGNOSTIC");
    assert.match(v.line, /DIAGNOSTIC \(not a gate result\)/);
    assert.doesNotMatch(v.line, /ACCEPTANCE|PASS/);
  }
});

test("the December evidence: today's rules find what the old exit code hid", () => {
  // Not a re-judgement of that run, whose records lack most of what is now required.
  const old = JSON.parse(fs.readFileSync(new URL("../logs/c3-runtime/2026-12-15-r1-pass/r1-chromium.json", import.meta.url), "utf8"));
  assert.equal(old.summary.fail, 0);
  assert.equal(C.verdict({ mode: "acceptance", requested: C.BROWSERS, outputs: { chromium: old, firefox: old }, infraRc: 0 }).exit, 1);
});

test("hostedTargets refuses a manifest that cannot name each file once", () => {
  assert.equal(T["capture-worker.js"].url, `${PROXY}/call/assets/${BUILD}/capture-worker.js`);
  assert.throws(() => C.hostedTargets(`${PROXY}/`, MANIFEST));
  assert.throws(() => C.hostedTargets(PROXY, { ...MANIFEST, build_id: "../x" }));
  assert.throws(() => C.hostedTargets(PROXY, { ...MANIFEST, assets: MANIFEST.assets.slice(0, 5) }));
  assert.throws(() => C.hostedTargets(PROXY, { ...MANIFEST, assets: [...MANIFEST.assets, MANIFEST.assets[5]] }));
});
