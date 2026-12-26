// SPDX-License-Identifier: AGPL-3.0-or-later
// add-call-e2ee C3 R1: every pass/fail predicate of the browser harness, as pure functions over
// plain data (hook records, proxy request lists, DOM samples, the page manifest), plus the coverage
// matrix that says which of them each browser must satisfy. The driver (r1-exec.mjs) only collects.
// Written against openspec/changes/add-call-e2ee/reviews/2026-12-26-c3-r1-harness-review.md.
//
//   node --test clients/call-crypto/browser/r1-checks.test.mjs
//
// A predicate returns { ok, problems, ...detail }:
//   ok true   every condition was observed;
//   ok false  a condition failed, OR the evidence it depends on is missing, unreadable or timed out;
//   ok null   not exercised: the evidence is complete and shows that the engine never got there.
// Only the matrix decides what null means. In acceptance mode it fails a required cell.
//
// Data shapes:
//   read   { status: "present", page, hooks } | { status: "absent", page } | { status: "error", error }
//   hooks  { installed, addModule: [{raw, base, state, error}], nodes: [{name, ok, messages, error}],
//            workers: [{raw, base, opts, ok, types, supported, errors, error}], csp: [{directive, blocked}] }
//   wait   { value, timedOut }        value is null when it could not be read
//   seen   { path, status, altered, policyApplied, csp, upstream: {status, type, sha256} } per proxied request

export const BROWSERS = ["chromium", "firefox"];
export const MODES = ["acceptance", "diagnostic"];
export const PAGES = ["host", "guest"];

/** Observation window after a terminal state, and the two-sample counter growth. */
export const LIMITS = Object.freeze({ observeMs: 5000, growMs: 5000, minFrames: 10, minGrowth: 5 });

/** The hosted files: the one API that may load each, and the processor it registers. */
export const HOSTED = Object.freeze({
  "capture-worker.js": { api: "Worker" },
  "capture-worklet.js": { api: "addModule", processor: "capture" },
  "render-worklet.js": { api: "addModule", processor: "render" },
});
const WORKER = "capture-worker.js";
const WORKLETS = Object.keys(HOSTED).filter((f) => HOSTED[f].processor);
/** What the page itself loads in each engine. Chromium has MediaStreamTrackProcessor on the window. */
export const EXPECTED_FILES = Object.freeze({ chromium: WORKLETS, firefox: Object.keys(HOSTED) });

const result = (problems, detail = {}) => ({ ok: problems.length === 0, problems, ...detail });
const notExercised = (why, detail = {}) => ({ ok: null, problems: [], notExercised: why, ...detail });
const list = (v) => (Array.isArray(v) ? v : []);
const js = (type) => /^text\/javascript(\s*;|$)/i.test(String(type ?? ""));

// ── exact URLs ───────────────────────────────────────────────────────────────────────────────

/** `{file: {url, path, sha256, api, processor}}` from the base origin, the build id and the names. */
export function hostedTargets(base, manifest) {
  if (new URL(base).origin !== base) throw new Error(`base is not an origin: ${base}`);
  if (!/^[0-9a-f]{16,64}$/.test(manifest?.build_id ?? "")) throw new Error("manifest has no valid build id");
  return Object.fromEntries(
    Object.entries(HOSTED).map(([name, h]) => {
      const entries = list(manifest.assets).filter((a) => a.name === name);
      if (entries.length !== 1 || !/^[0-9a-f]{64}$/.test(entries[0].sha256 ?? "")) throw new Error(`manifest does not list ${name} once with a sha256`);
      const path = `/call/assets/${manifest.build_id}/${name}`;
      return [name, { ...h, name, path, url: `${base}${path}`, sha256: entries[0].sha256 }];
    }),
  );
}

/** Every path the page may request from its own origin. `/favicon.ico` is the browser's own. */
export const allowedPaths = (manifest) => new Set(["/call", "/favicon.ico", ...list(manifest?.assets).map((a) => `/call/assets/${manifest.build_id}/${a.name}`)]);

/** The URL an attempt resolves to in its document, or null when it does not parse. */
export function resolveAttempt(a) {
  try {
    return new URL(a.raw, a.base).href;
  } catch {
    return null;
  }
}
const attemptsOf = (hooks) => [
  ...list(hooks?.addModule).map((a) => ({ ...a, api: "addModule", url: resolveAttempt(a) })),
  ...list(hooks?.workers).map((a) => ({ ...a, api: "Worker", url: resolveAttempt(a) })),
];
const isTarget = (a, t) => a.api === t.api && a.url === t.url;
const at = (hooks, target) => attemptsOf(hooks).filter((a) => isTarget(a, target));

/** Attempts that are not exactly an expected file through the one API that may load it. */
export const strayAttempts = (hooks, targets) =>
  attemptsOf(hooks)
    .filter((a) => !Object.values(targets).some((t) => isTarget(a, t)))
    .map((a) => `${a.api}(${String(a.url ?? a.raw).slice(0, 160)})`);

/** Requests at the test proxy outside the page's closed set: another path, a query, another file. */
export const strayRequests = (seen, manifest) => {
  const allowed = allowedPaths(manifest);
  return [...new Set(list(seen).map((s) => s.path).filter((p) => !allowed.has(p)))].map((p) => String(p).slice(0, 160));
};

// ── evidence quality ─────────────────────────────────────────────────────────────────────────

const HOOKS = ["addModule", "node", "worker", "csp"];
/** Problems that make a page's hook record unusable. An evaluation failure is never "absent". */
export function hookProblems(page) {
  const who = page?.who ?? "page";
  const read = page?.read;
  if (!read) return [`${who}: hooks were never read`];
  if (read.status === "error") return [`${who}: hooks unreadable: ${read.error ?? "evaluation failed"}`];
  if (read.status === "absent") return [`${who}: hooks are not installed`];
  const h = read.hooks;
  if (read.status !== "present" || !h || ![h.addModule, h.nodes, h.workers, h.csp].every(Array.isArray)) return [`${who}: hook record is malformed`];
  return HOOKS.filter((k) => h.installed?.[k] !== true).map((k) => `${who}: the ${k} hook did not install`);
}
const pageProblems = (page, targets) => {
  const p = hookProblems(page);
  if (p.length) return p;
  return strayAttempts(page.read.hooks, targets).map((s) => `${page.who}: load from an unexpected URL: ${s}`);
};

/** A wait that must have been satisfied, by a value that passes `want`. */
export function waitProblems(name, w, want) {
  if (!w || typeof w !== "object") return [`${name}: never sampled`];
  if (w.timedOut !== false) return [`${name}: timed out (last value ${JSON.stringify(w.value ?? null)})`];
  const ok = typeof want === "function" ? want(w.value) : w.value === want;
  return ok ? [] : [`${name}: ${JSON.stringify(w.value ?? null)}${typeof want === "function" ? "" : `, wanted ${JSON.stringify(want)}`}`];
}

/** One matcher for a CSP message, used wherever the console is evidence for or against a refusal. */
export const isCspConsole = (text) => /content[-\s]security[-\s]policy|\bcsp\b/i.test(String(text ?? ""));

// ── positive cells ───────────────────────────────────────────────────────────────────────────

/** Acceptance needs the first, unflagged connection; BYPASS and PREF are recorded, never accepted. */
export function checkRelayTrust({ relay, hostState }) {
  const p = waitProblems("owner connection", hostState, "connected");
  if (relay !== "normal") p.push(`relay trust is ${relay ?? "failed"}, wanted normal`);
  return result(p, { relay: relay ?? "failed" });
}

export const checkPageTrust = (loaded) => result(waitProblems("page state", loaded, "invite_needed"));
export const checkHooks = (page) => result(hookProblems(page));

/** Every module and worker load of the page is an expected URL, and none of the expected is missing. */
export function checkUrls(page, targets, files) {
  const p = pageProblems(page, targets);
  if (!hookProblems(page).length) for (const f of files) if (!at(page.read.hooks, targets[f]).length) p.push(`${page.who}: no load of ${targets[f].url}`);
  return result(p, { attempts: attemptsOf(page?.read?.hooks).map((a) => `${a.api} ${a.url}`) });
}

export function checkModule(page, file, targets) {
  const p = hookProblems(page);
  const calls = p.length ? [] : at(page.read.hooks, targets[file]);
  if (!p.length && !calls.length) p.push(`${page.who}: addModule was never called with ${targets[file].url}`);
  for (const c of calls) if (c.state !== "resolved") p.push(`${page.who}: addModule ${c.state}${c.error ? ` (${c.error})` : ""}`);
  return result(p, { calls: calls.map((c) => c.state) });
}

export function checkNode(page, processor) {
  const p = hookProblems(page);
  const nodes = p.length ? [] : page.read.hooks.nodes.filter((n) => n.name === processor);
  if (!p.length && !nodes.length) p.push(`${page.who}: no AudioWorkletNode("${processor}") was constructed`);
  for (const n of nodes) if (n.ok !== true) p.push(`${page.who}: AudioWorkletNode("${processor}") threw ${n.error ?? "an unknown error"}`);
  return result(p, { nodes: nodes.length });
}

export function checkProcess(page, processor) {
  const p = hookProblems(page);
  const nodes = p.length ? [] : page.read.hooks.nodes.filter((n) => n.name === processor && n.ok === true);
  if (!p.length && !nodes.some((n) => n.messages > 0)) p.push(`${page.who}: "${processor}" posted nothing from process()`);
  return result(p, { messages: nodes.map((n) => n.messages) });
}

/** The capture worker as the PAGE constructs it. Null when this engine never constructs one. */
export function checkWorkerReady(page, targets) {
  const p = pageProblems(page, targets);
  if (p.length) return result(p);
  const ws = at(page.read.hooks, targets[WORKER]);
  if (!ws.length) return notExercised("the page constructed no capture worker in this engine");
  for (const w of ws) {
    if (w.ok !== true) p.push(`${page.who}: the Worker constructor threw ${w.error ?? "an unknown error"}`);
    else if (!(w.types?.ready >= 1)) p.push(`${page.who}: the worker never posted ready`);
    if (list(w.errors).length) p.push(`${page.who}: the worker reported ${w.errors.length} error event(s)`);
  }
  return result(p, { workers: ws.map((w) => ({ types: w.types, supported: w.supported ?? null })) });
}

/** Frames are required as soon as any worker reports support. */
export function checkWorkerFrames(page, targets) {
  const p = pageProblems(page, targets);
  if (p.length) return result(p);
  const ws = at(page.read.hooks, targets[WORKER]);
  if (!ws.length) return notExercised("the page constructed no capture worker in this engine");
  const sup = ws.filter((w) => w.supported === true);
  if (!sup.length) return ws.every((w) => w.supported === false) ? notExercised("the worker reports no MediaStreamTrackProcessor, so it runs no frame loop") : result([`${page.who}: a worker never reported whether it is supported`]);
  if (!sup.some((w) => w.types?.frame > 0)) p.push(`${page.who}: the worker reports support but posted no frame`);
  return result(p, { frames: sup.map((w) => w.types?.frame ?? 0) });
}

export function checkCspEvents(page) {
  const p = hookProblems(page);
  if (!p.length) for (const c of page.read.hooks.csp) p.push(`${page.who}: ${c.directive} blocked ${c.blocked}`);
  return result(p);
}

/** No CSP message on any console. A page whose console produced nothing at all proves nothing. */
export function checkConsole({ messages, counts, pages = PAGES }) {
  const p = [];
  for (const who of pages) if (!(counts?.[who] > 0)) p.push(`${who}: no console message of any kind was captured, so silence is not evidence`);
  for (const m of list(messages)) if (m.csp === true || isCspConsole(m.text)) p.push(`${m.who}: ${String(m.text).slice(0, 200)}`);
  return result(p, { captured: counts ?? null });
}

/** Sensitivity of the console check: a refusal this run caused must reach the matcher. */
export function checkConsoleSensitivity({ messages, base }) {
  const hits = list(messages).filter((m) => isCspConsole(m.text) && String(m.text).includes(`${base}/call/assets/`));
  return hits.length ? result([], { sample: String(hits[0].text).slice(0, 300) }) : notExercised("the refusal produced no console message, so a clean console says nothing about refused files here");
}

export const checkEngineNodes = (who, count) => result(count >= 2 ? [] : [`${who}: the engine reported ${count ?? "no"} AudioWorklet node(s), wanted capture and render`], { nodes: count ?? 0 });

const count = (v) => (typeof v === "number" && Number.isInteger(v) && v >= 0 ? v : typeof v === "string" && /^\d+$/.test(v) ? Number(v) : null);
/**
 * Continuing ingress: the page's frame counter passes the first threshold and then keeps growing.
 * The counter is moq's accepted-ingress count, taken before the decoder, so this is never "decode".
 */
export function checkIngress(views) {
  const p = [];
  for (const who of PAGES) {
    const v = views?.[who];
    const first = waitProblems(`${who} sees the peer's frames`, v?.first, (x) => count(x) > LIMITS.minFrames);
    p.push(...first);
    if (first.length) continue;
    const b = count(v.second);
    if (b === null) p.push(`${who}: the second frame sample is unreadable`);
    else if (b - count(v.first.value) < LIMITS.minGrowth) p.push(`${who}: frames went ${v.first.value} → ${b}, wanted +${LIMITS.minGrowth}`);
    if (!(v.ms >= LIMITS.growMs)) p.push(`${who}: samples are ${v.ms ?? 0} ms apart, wanted ${LIMITS.growMs}`);
  }
  return result(p, { frames: Object.fromEntries(PAGES.map((w) => [w, [views?.[w]?.first?.value ?? null, views?.[w]?.second ?? null]])) });
}

/** What the page shows with no reference to hooks. Each pass must satisfy it alone. */
export function contractProblems(dom) {
  const p = [...waitProblems("page state", dom?.loaded, "invite_needed"), ...waitProblems("owner admission", dom?.ownerReady, "owner_ready"), ...waitProblems("guest admission", dom?.guestReady, "guest_ready")];
  for (const who of PAGES) {
    p.push(...waitProblems(`${who} connection`, dom?.[who]?.state, "connected"));
    p.push(...waitProblems(`${who} video`, dom?.[who]?.video, "video_live"));
    p.push(...waitProblems(`${who} audio`, dom?.[who]?.audio, "audio_live"));
  }
  return p;
}
export function checkCapture(dom) {
  const p = [];
  for (const who of PAGES) p.push(...waitProblems(`${who} video`, dom?.[who]?.video, "video_live"), ...waitProblems(`${who} audio`, dom?.[who]?.audio, "audio_live"));
  return result(p);
}
export const checkContract = (dom) => result(contractProblems(dom));
/** Agreement counts only between two passes that each hold: two equal failures do not agree. */
export function checkAgreement(instrumented, uninstrumented) {
  const p = [...contractProblems(instrumented).map((x) => `instrumented ${x}`), ...contractProblems(uninstrumented).map((x) => `uninstrumented ${x}`)];
  for (const who of PAGES) if (instrumented?.[who]?.codec !== uninstrumented?.[who]?.codec) p.push(`${who}: codec ${instrumented?.[who]?.codec} became ${uninstrumented?.[who]?.codec}`);
  return result(p);
}

/** The hook object is absent from a page that was really evaluated. */
export function checkAbsent(page, pageUrl) {
  const r = page?.read;
  if (r?.status === "absent" && r.page === pageUrl) return result([]);
  if (r?.status === "absent") return result([`${page.who}: evaluated in ${r.page ?? "an unknown document"}, not ${pageUrl}`]);
  if (r?.status === "present") return result([`${page.who}: the hook object is present`]);
  return result([`${page?.who ?? "page"}: ${r ? `evaluation failed: ${r.error ?? "unknown"}` : "never evaluated"}`]);
}

/** DELIVERY only: the exact URLs this engine's pages loaded answer 200 JavaScript with the manifest's bytes. */
export function checkDelivery({ pages, files, targets, delivered }) {
  const p = [];
  for (const f of files) {
    for (const page of pages ?? []) {
      const bad = hookProblems(page);
      if (bad.length) p.push(...bad);
      else if (!at(page.read.hooks, targets[f]).length) p.push(`${page.who}: never loaded ${targets[f].url}`);
    }
    p.push(...deliveryProblems(targets[f], delivered?.[f]));
  }
  if (!files.length) p.push("no file is expected");
  return result([...new Set(p)], { delivered });
}
export function deliveryProblems(target, d) {
  if (!d) return [`${target.name}: not fetched`];
  const p = [];
  if (d.url !== target.url) p.push(`${target.name}: fetched ${d.url}, wanted ${target.url}`);
  if (d.status !== 200) p.push(`${target.name}: status ${d.status}`);
  if (!js(d.type)) p.push(`${target.name}: content type ${d.type}`);
  if (d.sha256 !== target.sha256) p.push(`${target.name}: bytes differ from the manifest`);
  return p;
}

/**
 * Destinations of the requests the browser driver OBSERVED. AudioWorklet module requests are not
 * among them. blob: is allowed for media only, as the served policy has it; data: never.
 */
export function checkDestinations({ requests, origin, relayOrigin, manifest, pages = PAGES }) {
  const p = [];
  const allowed = allowedPaths(manifest);
  const counts = {};
  let relaySessions = 0;
  for (const q of list(requests)) {
    counts[q.who] = (counts[q.who] ?? 0) + 1;
    let u = null;
    try {
      u = new URL(q.url);
    } catch {}
    const shown = String(q.url).split(/[?#]/)[0].slice(0, 120);
    if (!u) p.push(`${q.who}: unparseable request ${shown}`);
    else if (u.protocol === "blob:" && q.type === "media") continue;
    else if (u.protocol === "https:" && u.origin === relayOrigin) relaySessions++;
    else if (u.protocol !== "https:" || u.origin !== origin) p.push(`${q.who}: request to ${shown}`);
    else if (!allowed.has(u.pathname) || u.search) p.push(`${q.who}: request outside the page's files: ${shown}${u.search ? " (with a query)" : ""}`);
  }
  for (const who of pages) if (!counts[who]) p.push(`${who}: no request was observed`);
  return result(p, { observed: counts, relaySessions });
}

/** The CSP the header policy file prescribes for these relay origins. */
export function expectedCsp(headerSpec, relays) {
  const csp = headerSpec?.common?.["Content-Security-Policy"];
  if (typeof csp !== "string" || !csp.includes("{relays}") || !list(relays).length) throw new Error("no CSP template or no relay origin");
  return csp.replaceAll("{relays}", relays.join(" "));
}
/** `served` comes from a verified GET; what the browser saw must match too wherever it can be read. */
export function checkServedCsp({ served, expected, browser = {} }) {
  const p = [];
  if (typeof expected !== "string" || !expected) p.push("no expected policy");
  if (served !== expected) p.push(`the shell was served ${JSON.stringify(served ?? null)}, wanted ${JSON.stringify(expected)}`);
  for (const [who, csp] of Object.entries(browser)) if (csp != null && csp !== expected) p.push(`${who}: the browser received ${JSON.stringify(csp)}`);
  return result(p, { csp: served ?? null, browserRead: Object.entries(browser).filter(([, v]) => v != null).map(([k]) => k) });
}

// ── through the test-only proxy ──────────────────────────────────────────────────────────────

const hitsOf = (seen, path) => list(seen).filter((s) => s.path === path);
const upstreamProblems = (target, s) => [
  ...(s.upstream?.status === 200 ? [] : [`upstream answered ${s.upstream?.status ?? "nothing"} for ${target.name} before the alteration`]),
  ...(s.upstream?.sha256 === target.sha256 ? [] : [`upstream bytes for ${target.name} differ from the manifest`]),
  ...(js(s.upstream?.type) ? [] : [`upstream type for ${target.name} was ${s.upstream?.type}`]),
];

/** The unaltered control: the exact module requests crossed the proxy and nothing was changed. */
export function checkControlRequests({ seen, files, targets, manifest, expected }) {
  const p = strayRequests(seen, manifest).map((s) => `unexpected request ${s}`);
  const altered = list(seen).filter((s) => s.altered);
  if (altered.length) p.push(`${altered.length} response(s) were altered in the control`);
  const shells = hitsOf(seen, "/call");
  if (!shells.length) p.push("the shell never crossed the proxy");
  if (shells.some((s) => s.status !== 200 || s.csp !== expected)) p.push("the control's shell or its policy is not the served one");
  for (const f of files) {
    const hits = hitsOf(seen, targets[f].path);
    if (!hits.length) p.push(`${f}: no request for ${targets[f].path} crossed the proxy`);
    for (const s of hits) p.push(...upstreamProblems(targets[f], s), ...(s.status === 200 ? [] : [`${f}: answered ${s.status}`]));
  }
  return result([...new Set(p)], { requests: list(seen).map((s) => `${s.status} ${s.path}`) });
}
/** One party of the control: every file this engine loads was loaded, exactly, and ran. */
export function checkExecution(page, files, targets) {
  const p = [...checkUrls(page, targets, files).problems];
  for (const f of files) {
    if (HOSTED[f].api === "Worker") {
      const r = checkWorkerReady(page, targets);
      if (r.ok !== true) p.push(...(r.problems.length ? r.problems : [`${page.who}: ${r.notExercised}`]));
    } else p.push(...checkModule(page, f, targets).problems, ...checkNode(page, HOSTED[f].processor).problems, ...checkProcess(page, HOSTED[f].processor).problems);
  }
  return result([...new Set(p)]);
}

/** Page video codes that mean the capture pipeline failed (not idle, starting, muted or no device). */
export const VIDEO_FAILED = ["video_unavailable", "video_encoder_error"];

/**
 * A hosted file that must not run. `kind` is "404", "wrong-type" or "csp" (with `directive`).
 * `forced` marks the capture-worker probe, where the harness and not the page constructs the worker.
 * `pages` holds reads and DOM samples taken AFTER the observation window; `settled` is the wait for
 * the terminal state that preceded it.
 */
export function checkNegative({ file, kind, directive, targets, manifest, expectPages, pages, seen, observedMs, forced = false }) {
  const target = targets[file];
  const p = strayRequests(seen, manifest).map((s) => `unexpected request ${s}`);
  if (!(observedMs >= LIMITS.observeMs)) p.push(`observed ${observedMs ?? 0} ms after the terminal state, wanted ${LIMITS.observeMs}`);
  const hits = hitsOf(seen, target.path);
  const detail = { target: target.url, requests: hits.length, kind, outcomes: [] };

  const present = [];
  for (const who of expectPages) {
    const page = list(pages).find((x) => x.who === who);
    const bad = page ? pageProblems(page, targets) : [`${who}: this page never opened`];
    p.push(...bad);
    if (page && !hookProblems(page).length) present.push(page);
  }
  const attempts = present.flatMap((page) => at(page.read.hooks, target).map((a) => ({ who: page.who, ...a })));
  const violations = present.flatMap((page) => page.read.hooks.csp.map((c) => ({ who: page.who, ...c })));

  // The alteration, and only it, happened to the exact target.
  const altered = list(seen).filter((s) => s.altered);
  const alteredPath = kind === "csp" ? "/call" : target.path;
  for (const s of altered) if (s.path !== alteredPath) p.push(`the proxy altered ${s.path}, not ${alteredPath}`);
  if (kind === "csp") {
    const shells = hitsOf(seen, "/call");
    if (!shells.length || shells.some((s) => !s.altered || s.policyApplied !== true || s.status !== 200)) p.push("the narrowed policy was not applied to every shell response");
  }

  // The engine never tried: only the page's own worker can be legitimately unexercised.
  if (!forced && target.api === "Worker" && !p.length && !attempts.length && !hits.length && !violations.length) {
    // A page that never connected or never captured did not get far enough to show that.
    const short = present.filter((x) => x.state !== "connected" || x.video !== "video_live").map((x) => `${x.who}: no worker was constructed, and the page is ${JSON.stringify([x.state ?? null, x.video ?? null])}, not capturing without one`);
    return short.length ? result(short, detail) : notExercised("the page captured without constructing a worker in this engine", detail);
  }

  for (const page of present) if (!attempts.some((a) => a.who === page.who)) p.push(`${page.who}: no load of ${target.url} was attempted`);
  if (kind === "csp") {
    if (hits.length) p.push(`the refused file was requested ${hits.length} time(s)`);
    for (const v of violations) if (!String(v.directive).startsWith(directive) || v.blocked !== target.url) p.push(`${v.who}: unrelated violation: ${v.directive} blocked ${v.blocked}`);
    // Required where a worker is constructed; a refused worklet module is reported by Firefox only.
    if (target.api === "Worker") for (const page of present) if (!violations.some((v) => v.who === page.who && String(v.directive).startsWith(directive) && v.blocked === target.url)) p.push(`${page.who}: no ${directive} violation names ${target.url}`);
  } else {
    if (!hits.length) p.push(`no request for ${target.path} reached the proxy`);
    for (const s of hits) {
      if (!s.altered) p.push(`a response for ${target.path} was not altered`);
      p.push(...upstreamProblems(target, s));
    }
    for (const v of violations) p.push(`${v.who}: a policy violation confounds this case: ${v.directive} blocked ${v.blocked}`);
  }

  for (const a of attempts) {
    if (target.api === "Worker") {
      const errors = list(a.errors).length + (a.ok !== true && a.error ? 1 : 0);
      detail.outcomes.push(`${a.who}: ${errors} error(s), ready ${a.types?.ready ?? 0}`);
      if (a.types?.ready) p.push(`${a.who}: the worker posted ready`);
      if (!errors) p.push(`${a.who}: the worker reported no error`);
    } else {
      detail.outcomes.push(`${a.who}: ${a.state}${a.error ? ` (${a.error})` : ""}`);
      if (a.state !== "rejected" || !a.error) p.push(`${a.who}: addModule is ${a.state}${a.error ? "" : " with no error"}, wanted rejected`);
    }
  }

  detail.page = {};
  for (const page of present) {
    detail.page[page.who] = { state: page.state ?? null, video: page.video ?? null, audio: page.audio ?? null };
    if (page.settled?.timedOut !== false) p.push(`${page.who}: the terminal state was not reached in time`);
    const wantState = forced ? "invite_needed" : "connected";
    if (page.state !== wantState) p.push(`${page.who}: page state is ${JSON.stringify(page.state ?? null)} after the window, wanted ${wantState}`);
    if (target.processor && page.read.hooks.nodes.some((n) => n.name === target.processor && n.ok === true)) p.push(`${page.who}: a "${target.processor}" node was constructed`);
    if (forced) continue;
    if (target.api === "Worker" && !VIDEO_FAILED.includes(page.video)) p.push(`${page.who}: video is ${JSON.stringify(page.video ?? null)} after the window, wanted ${VIDEO_FAILED.join(" or ")}`);
    if (target.processor && !/^audio_/.test(page.audio ?? "")) p.push(`${page.who}: the audio state is unreadable`);
    if (target.processor === "capture" && page.audio === "audio_live") p.push(`${page.who}: audio is live without its capture worklet`);
    // A render refusal isolates render only if capture ran beside it.
    if (target.processor === "render") p.push(...checkModule(page, "capture-worklet.js", targets).problems, ...checkProcess(page, "capture").problems);
  }
  return result([...new Set(p)], detail);
}

// ── the forced capture-worker probe ──────────────────────────────────────────────────────────

const PROBE = { forced: true, scope: "the harness constructed this worker; it does not show that the page selects it" };
export function checkProbeReady({ page, targets, probe, observedMs }) {
  const p = pageProblems(page, targets);
  if (!(observedMs >= LIMITS.observeMs)) p.push(`observed ${observedMs ?? 0} ms, wanted ${LIMITS.observeMs}`);
  if (page?.state !== "invite_needed") p.push(`page state is ${JSON.stringify(page?.state ?? null)}, wanted invite_needed`);
  if (probe?.first?.type !== "ready") p.push(`first worker message: ${JSON.stringify(probe?.first ?? null)}${probe?.error ? ` (${probe.error})` : ""}, wanted ready`);
  if (!hookProblems(page).length) {
    const ws = at(page.read.hooks, targets[WORKER]);
    if (ws.length !== 1) p.push(`${ws.length} workers at ${targets[WORKER].url}, wanted exactly the probe's`);
    for (const w of ws) {
      if (w.opts != null) p.push("the probe passed Worker options; the pinned code passes none");
      if (w.ok !== true || !(w.types?.ready >= 1)) p.push("the worker's ready message was not seen by the hook");
      if (list(w.errors).length) p.push(`the worker reported ${w.errors.length} error event(s)`);
    }
    p.push(...checkCspEvents(page).problems);
  }
  return result(p, { ...PROBE, supported: probe?.first?.supported ?? null });
}
export function checkProbeFrames({ probe }) {
  const s = probe?.first?.type === "ready" ? probe.first.supported : undefined;
  if (s === false) return notExercised("the worker reports no MediaStreamTrackProcessor, so it runs no frame loop", PROBE);
  if (s !== true) return result(["the worker never reported whether it is supported"], PROBE);
  const f = probe.frames;
  return result(f?.received > 0 ? [] : [`the worker reports support but delivered no frame: ${f?.error ?? "no reason recorded"}`], { ...PROBE, frames: f?.received ?? 0 });
}

// ── coverage matrix ──────────────────────────────────────────────────────────────────────────

const R = "required";
/** Open in this engine for `reason`. `unless` = it becomes a real cell if the run does exercise it. */
const open = (reason, unless = false) => ({ open: reason, unless });
const both = (level) => ({ chromium: level, firefox: level });
const NO_NATURAL_WORKER = open("Chromium captures on the main thread and never constructs the worker; see PROBE:capture-worker", true);
const NO_LOOP = open("no frame loop unless a worker reports MediaStreamTrackProcessor support", true);

/** Every cell of the gate, once. `matrix()[id][browser]` is "required" or an open reason. */
export function matrix() {
  const m = {
    "driver:completed": both(R),
    "P1:page-trust": both(R),
    "P1:relay-trust": both(R),
    "P1:served-csp": both(R),
    "P1:capture-live": both(R),
    "P1:ingress-frames": both(R),
    "P1:video-decoded": both(open("the page counts frames before the decoder; it exposes no decoded-output signal")),
    "P1:console-csp": both(R),
    "P1:delivery": both(R),
    "P1:destinations": both(R),
  };
  for (const who of PAGES) {
    m[`P1:${who}:hooks`] = both(R);
    m[`P1:${who}:urls`] = both(R);
    m[`P1:${who}:csp-events`] = both(R);
    for (const proc of ["capture", "render"]) for (const step of ["module", "node", "process"]) m[`P1:${who}:${proc}-${step}`] = both(R);
    m[`P1:${who}:engine-nodes`] = { chromium: R, firefox: open("Firefox has no engine-side node report; its evidence is the realm hooks") };
    m[`P1:${who}:worker-ready`] = { chromium: NO_NATURAL_WORKER, firefox: R };
    m[`P1:${who}:worker-frames`] = both(NO_LOOP);
    m[`P2:${who}:uninstrumented`] = both(R);
    m[`N:control:${who}:execution`] = both(R);
  }
  m["P2:contract"] = both(R);
  m["P2:ingress-frames"] = both(R);
  m["P2:render-attached"] = both(open("the DOM exposes no remote-audio attachment signal; audio-receive-state is API availability only"));
  m["N:control:contract"] = both(R);
  m["N:control:requests"] = both(R);
  for (const f of WORKLETS) for (const kind of ["404", "wrong-type"]) m[`N:${f}:${kind}`] = both(R);
  for (const kind of ["404", "wrong-type"]) m[`N:${WORKER}:${kind}`] = { chromium: NO_NATURAL_WORKER, firefox: R };
  m["N:csp:worker-src-none"] = { chromium: NO_NATURAL_WORKER, firefox: R };
  m["N:csp:script-src-excludes-capture"] = both(R);
  m["N:csp:script-src-excludes-render"] = both(R);
  m["N:csp:console-sensitivity"] = { chromium: open("Chromium printed nothing for a refused worklet module; the probe's worker-src refusal may print", true), firefox: R };
  m["N:page-error:capture-worklet"] = both(open("the page has no error code for a capture worklet that fails to load"));
  m["N:page-error:render-worklet"] = both(open("the page has no error code for a render worklet that fails to load"));
  for (const c of ["ready", "delivery", "404", "wrong-type", "worker-src-none"]) m[`PROBE:capture-worker:${c}`] = both(R);
  m["PROBE:capture-worker:frames"] = both(NO_LOOP);
  return m;
}

/**
 * Fold one browser's records over the matrix. A record is { cell, ok } or a note with no cell.
 * Any recorded false fails. In acceptance mode a required cell with no record, or with a null one,
 * fails too; in diagnostic mode it is only listed. An open cell is never a pass.
 */
export function summarize(browser, mode, records) {
  if (!BROWSERS.includes(browser)) throw new Error(`unknown browser ${browser}`);
  if (!MODES.includes(mode)) throw new Error(`unknown mode ${mode}`);
  const m = matrix();
  const out = { browser, mode, required: 0, requiredPassed: 0, pass: 0, fail: [], unmet: [], open: [], notes: 0 };
  for (const [cell, levels] of Object.entries(m)) {
    const level = levels[browser];
    const recs = list(records).filter((r) => r.cell === cell);
    const failed = recs.some((r) => r.ok === false);
    const passed = recs.length > 0 && recs.every((r) => r.ok === true);
    if (level === R) {
      out.required++;
      if (passed) {
        out.requiredPassed++;
        out.pass++;
      } else if (failed) out.fail.push(cell);
      else (mode === "acceptance" ? out.fail : out.unmet).push(cell);
    } else if (failed) out.fail.push(cell);
    else if (passed && level.unless) out.pass++;
    else out.open.push(cell);
  }
  for (const r of list(records)) {
    if (r.cell != null && !(r.cell in m)) out.fail.push(`unknown cell ${r.cell}`);
    else if (r.cell == null && r.ok === false) out.fail.push(r.name ?? "unnamed");
    else if (r.cell == null) out.notes++;
  }
  return out;
}

/**
 * The run's result from the browsers' own result files. Only acceptance mode with both browsers,
 * every required cell and a clean stack ends in "REQUIRED CELLS PASS", and the open cells are part
 * of that line. Diagnostic mode can only end in "DIAGNOSTIC".
 */
export function verdict({ mode, requested, outputs, infraRc }) {
  if (!MODES.includes(mode)) throw new Error(`unknown mode ${mode}`);
  const fail = [];
  const openCells = [];
  const summaries = {};
  if (infraRc !== 0) fail.push(`run rc=${infraRc}`);
  const missing = BROWSERS.filter((b) => !list(requested).includes(b));
  for (const b of list(requested)) {
    const o = outputs?.[b];
    if (!BROWSERS.includes(b)) fail.push(`unknown browser ${b}`);
    else if (!o || !Array.isArray(o.results)) fail.push(`${b}: no readable result`);
    else {
      if (o.browser !== b) fail.push(`${b}: the result is for ${o.browser}`);
      if (o.mode !== mode) fail.push(`${b}: the result is from ${o.mode} mode`);
      const s = (summaries[b] = summarize(b, mode, o.results));
      fail.push(...s.fail.map((c) => `${b}/${c}`));
      openCells.push(...s.open.map((c) => `${b}/${c}`));
    }
  }
  const builds = new Set(list(requested).map((b) => outputs?.[b]?.build).filter(Boolean));
  if (builds.size > 1) fail.push(`the browsers ran different page builds: ${[...builds].join(", ")}`);
  let status = "REQUIRED CELLS PASS";
  if (mode === "diagnostic") status = "DIAGNOSTIC";
  else if (missing.length) status = "INCOMPLETE";
  else if (fail.length) status = "FAIL";
  const exit = fail.length ? 1 : status === "INCOMPLETE" ? 4 : 0;
  const tally = Object.values(summaries).map((s) => `${s.browser} ${s.requiredPassed}/${s.required}`).join(", ") || "none";
  const line = [
    `R1 ${mode === "diagnostic" ? "DIAGNOSTIC (not a gate result)" : `ACCEPTANCE RUN: ${status}`}`,
    ...(missing.length ? [`not run: ${missing.join(", ")}`] : []),
    `required cells: ${tally}`,
    `fail=${fail.length}`,
    `OPEN=${openCells.length} (not passed): ${openCells.join(" ") || "none"}`,
  ].join(" | ");
  return { status, exit, line, fail, open: openCells, missing, summaries };
}
