// Each guarantee of call/feed.ts, a change to the module that breaks it, and the tests of
// call/feed.test.ts that must then fail (reconnect r3 §6: "every test names what must make it fail").
//
// For every entry of MUTANTS the module's text is changed in exactly one place, the changed copy is
// put beside an unchanged copy of feed.test.ts in a temporary directory, and the file is run there.
// The mutant must make the run fail, and the tests named in `kills` must be among the failures. The
// unchanged module is run the same way first and must pass everything. A `find` text that no longer
// occurs exactly once fails its test: the list cannot rot silently.
//
// Not in the list, because one change cannot show them: the guards that stand twice. A feed that is
// no longer the installed one is kept from the readers by its listener being removed and its timers
// cleared at the fence, and again by the identity check before each reader call; a derivation's
// answer is kept from a closed feed by its request being withdrawn, and again by the check when it
// answers. Taking either one away alone changes nothing a test can see.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const source = readFileSync(join(here, "feed.ts"), "utf8");
const TEST = "feed.test.ts";
/** What feed.ts imports at run time (its other imports are types). */
const BESIDE = ["invite.ts", "b58.ts"];

/** name, the guarantee it breaks, the one place changed, the tests that must fail. */
const MUTANTS = [
  // ---- F1: which paths count ----
  {
    name: "another-opaque-counts",
    breaks: "a path under another opaque segment is not the label's",
    find: "    if (opaque !== c.opaque) return; // another segment under this label: not this label's path\n",
    put: "",
    kills: [/^T17 F1 a path counts only/],
  },
  {
    name: "another-opaque-counts-after-derivation",
    breaks: "paths kept during a derivation are counted only under the derived segment",
    find: "      for (const key of c.pending) if (key.startsWith(`${opaque}/`)) c.epochs.add(key.slice(opaque.length + 1));",
    put: '      for (const key of c.pending) c.epochs.add(key.slice(key.indexOf("/") + 1));',
    kills: [/^T17 F1 while a label's opaque is being derived/],
  },
  {
    name: "removed-label-counts",
    breaks: "a removed label is not collected",
    find: " || !EPOCH_RE.test(epoch) || this.#removed(label)) return;",
    put: " || !EPOCH_RE.test(epoch)) return;",
    kills: [/^T17 F1 a path counts only/],
  },
  {
    name: "any-epoch-counts",
    breaks: "a path with an epoch C1 would refuse is never passed on",
    find: " || !EPOCH_RE.test(epoch) || this.#removed(label)) return;",
    put: " || this.#removed(label)) return;",
    kills: [/^T17 F1 a path counts only/],
  },
  {
    name: "any-label-counts",
    breaks: "a label outside the canonical form is not collected",
    find: "    if (!LABEL_RE.test(label) || !OPAQUE_RE.test(opaque)",
    put: "    if (!OPAQUE_RE.test(opaque)",
    kills: [/^T17 F1 a path counts only/],
  },
  {
    name: "withdrawal-during-derivation-lost",
    breaks: "a withdrawal that arrives while the label's segment is being derived is kept",
    find: "      else c.pending.delete(key);",
    put: "      else void key;",
    kills: [/^T17 F1 while a label's opaque is being derived/],
  },
  {
    name: "derivations-unbounded",
    breaks: "at most eight derivations are outstanding",
    find: "    while (this.#running.size < this.#limits.derivations && this.#queued.length > 0) {",
    put: "    while (this.#queued.length > 0) {",
    kills: [/^T17 F1 derivations are bounded and time out/],
  },
  {
    name: "derivation-never-given-up",
    breaks: "a label is answered or given up 10 s after it asked",
    find: "this.#known.has(label) ? 0 : this.#limits.deriveMs);",
    put: "this.#known.has(label) ? 0 : 86_400_000);",
    kills: [/^T17 F1 derivations are bounded and time out/],
  },
  {
    name: "derivation-answer-not-checked",
    breaks: "what a derivation answers is a segment only if it has the segment's form",
    find: "        (v) => this.#settled(label, typeof v === \"string\" && OPAQUE_RE.test(v) ? v : undefined),",
    put: "        (v) => this.#settled(label, v),",
    kills: [/^T17 F1 derivations are bounded and time out/],
  },
  {
    name: "feed-labels-unbounded",
    breaks: "a feed collects at most `labels` labels",
    find: "      if (this.#labels.size >= this.#limits.labels) return void this.#dropped++;\n      c = {",
    put: "      c = {",
    kills: [/^T17 bounds: a feed collects at most/],
  },
  {
    name: "newest-path-let-go",
    breaks: "at a label's bound the least epoch is let go, not the one that arrived",
    find: "    set.delete(least);",
    put: "    set.delete(key);",
    kills: [/^T17 bounds: a feed collects at most/],
  },
  // ---- F2: the full set, at install and on every change ----
  {
    name: "no-empty-set-at-install",
    breaks: "at install a reader whose label is absent is reconciled with the empty set",
    find: "        if (e.phase === \"ready\") this.#reconcile(feed, e);\n        else if (e.phase === \"failed\"",
    put: "        if (e.phase === \"ready\") feed.paths(e.label).length > 0 && this.#reconcile(feed, e);\n        else if (e.phase === \"failed\"",
    kills: [/^T17 F2 at install every reader is reconciled/],
  },
  {
    name: "new-reader-not-reconciled",
    breaks: "a reader is reconciled from the current feed's full set when its build is done",
    find: "    // From the feed that is current now, which need not be the one the build started under.\n    if (this.#feed) this.#reconcile(this.#feed, e);",
    put: "",
    kills: [/^T17 F2 a late peer gets a reader/, /^T17 F1 a path counts only/],
  },
  {
    name: "own-label-gets-a-reader",
    breaks: "the own label is left to the self reader",
    find: "    if (!this.#live(feed) || this.#skip(label)) return;",
    put: "    if (!this.#live(feed)) return;",
    kills: [/^T17 the own label is not given a reader here/],
  },
  // ---- F4: the timed rebuild ----
  {
    name: "rebuild-driven-by-the-next-event",
    breaks: "a failed reader is rebuilt after 10 s with no further announcement (r3's own must-fail)",
    find: "      e.phase = \"failed\";\n      if (this.#feed) this.#owe(this.#feed, e);",
    put: "      e.phase = \"failed\";",
    kills: [/^T17 F4 a reader factory rejects and no further announcement arrives/],
  },
  {
    name: "rebuilt-again-and-again",
    breaks: "a second failure waits for the next install",
    find: "          e.retried = true;\n",
    put: "",
    kills: [/^T17 F4 a reader factory rejects and no further announcement arrives/],
  },
  {
    name: "factory-without-a-limit",
    breaks: "a reader factory has 10 s",
    find: "    b.timer = this.#timers.set(() => this.#enter(() => this.#built(e, b, undefined, true)), this.#limits.factoryMs);",
    put: "    b.timer = undefined;",
    kills: [/^T17 F4 a factory that never settles/],
  },
  {
    name: "late-factory-result-used",
    breaks: "a factory result that comes after its limit is released and never used",
    find: "    if (b.done) return void (reader && this.#release(reader));",
    put: "    if (b.done && !reader) return;",
    kills: [/^T17 F4 a factory that never settles/],
  },
  {
    name: "rebuilt-though-withdrawn",
    breaks: "the timed rebuild is for a label that is still in the set when the time comes",
    find: "          if (!this.#live(feed) || e.phase !== \"failed\" || feed.paths(e.label).length === 0) return;",
    put: "          if (!this.#live(feed) || e.phase !== \"failed\") return;",
    kills: [/^T17 F4 the timed rebuild is for a label that is still in the set/],
  },
  {
    name: "no-timed-rebuild-under-the-next-install",
    breaks: "each install gives a failed reader its one timed rebuild",
    find: "      for (const e of this.#entries.values()) e.retried = false;\n",
    put: "",
    kills: [/^T17 F4 a reader factory rejects and no further announcement arrives/],
  },
  // ---- F3: an incomplete answer ----
  {
    name: "incomplete-not-offered-again",
    breaks: "an incomplete reconcile is offered again after 10 s with no event",
    find: "    if (!e.unreconciled) return;\n    e.timer = this.#timers.set(",
    put: "    if (e.unreconciled || !e.unreconciled) return;\n    e.timer = this.#timers.set(",
    kills: [/^T17 F3 an incomplete reconcile marks the label unreconciled/],
  },
  {
    name: "incomplete-not-recorded",
    breaks: "an incomplete answer marks the label unreconciled (F3)",
    find: "    e.unreconciled = answer !== \"complete\";",
    put: "    e.unreconciled = false;",
    kills: [/^T17 F3 an incomplete reconcile marks the label unreconciled/],
  },
  {
    name: "throwing-reconcile-stops-the-install",
    breaks: "a reader that throws from reconcile does not stop the others being served",
    find: "    try {\n      answer = e.reader.reconcile(set);\n    } catch {\n      answer = \"incomplete\";\n    }",
    put: "    answer = e.reader.reconcile(set);",
    kills: [/^T17 a reader that throws from reconcile/],
  },
  // ---- F5, install and the fence ----
  {
    name: "unsynced-feed-installed",
    breaks: "a feed whose initial set is not drained is not installed",
    find: "    const usable = () => !this.#closed && feed.synced && !feed.closed && feed.ended === undefined;",
    put: "    const usable = () => !this.#closed && !feed.closed && feed.ended === undefined;",
    kills: [/^T17 F5 a feed that ends is a loss/],
  },
  {
    name: "ended-feed-installed",
    breaks: "a feed that is over is not installed",
    find: "    const usable = () => !this.#closed && feed.synced && !feed.closed && feed.ended === undefined;",
    put: "    const usable = () => !this.#closed && feed.synced && !feed.closed;",
    kills: [/^T17 F5 a feed that ends is a loss/],
  },
  {
    name: "end-reported-twice",
    breaks: "the end of a feed is reported once",
    find: "  end(why: FeedEnd): void {\n    if (this.#closed || this.#ended) return;",
    put: "  end(why: FeedEnd): void {\n    if (this.#closed) return;",
    kills: [/^T17 F5 a feed that ends is a loss/],
  },
  {
    name: "announcement-after-the-end-taken",
    breaks: "a feed that is over takes no announcement",
    find: "  offer(path: unknown, active: boolean): void {\n    if (this.#closed || this.#ended) return;",
    put: "  offer(path: unknown, active: boolean): void {\n    if (this.#closed) return;",
    kills: [/^T17 F5 a feed that ends is a loss/],
  },
  {
    name: "handoff-without-a-cut",
    breaks: "an install over a current feed takes every reader offline first",
    find: "      if (!usable() || this.#feed === feed) return;\n      this.#cutNow();",
    put: "      if (!usable() || this.#feed === feed) return;\n      this.#fence();",
    kills: [/^T17 install over a current feed/],
  },
  {
    name: "closed-feed-still-reconciles",
    breaks: "the feed's identity and state are checked immediately before every reader call",
    find: "    return !this.#closed && this.#feed === feed && !feed.closed;",
    put: "    return !this.#closed && this.#feed === feed;",
    kills: [/^T17 calls made from inside a reader are run after the step under way/],
  },
  {
    name: "calls-from-inside-run-inside",
    breaks: "a call made from inside a reader is run after the step under way",
    find: "    if (this.#busy) return void this.#queue.push(step);\n",
    put: "",
    kills: [/^T17 calls made from inside a reader are run after the step under way/],
  },
  {
    name: "throwing-offline-stops-the-cut",
    breaks: "a reader that throws from offline() does not keep the others online",
    find: "      try {\n        e.reader.offline();\n      } catch {\n        // a reader that fails to go offline does not keep the others online\n      }",
    put: "      e.reader.offline();",
    kills: [/^T17 a reader that throws from offline\(\)/],
  },
  {
    name: "timers-survive-the-cut",
    breaks: "nothing a feed started is pending after the fence",
    find: "    for (const e of this.#entries.values()) {\n      this.#timers.clear(e.timer);\n      e.timer = undefined;\n    }\n  }\n\n  #cutNow",
    put: "    for (const e of this.#entries.values()) e.timer = undefined;\n  }\n\n  #cutNow",
    kills: [/^T17 the fence: after the loss step/],
  },
  // ---- collect() ----
  {
    name: "stream-end-not-a-loss",
    breaks: "a stream that ends ends the feed (F5)",
    find: "      if (!ev) return feed.end(\"ended\");",
    put: "      if (!ev) return;",
    kills: [/^T17 collect\(\)/],
  },
  {
    name: "stream-failure-not-a-loss",
    breaks: "a stream that throws fails the feed (F5)",
    find: "        return feed.end(\"failed\");",
    put: "        return;",
    kills: [/^T17 collect\(\)/],
  },
  {
    name: "stream-left-open",
    breaks: "closing the feed closes its stream",
    find: "  feed.adopt(() => stream.close());\n",
    put: "",
    kills: [/^T17 collect\(\)/],
  },
  // ---- close() and the session's bound ----
  {
    name: "readers-not-released-at-leave",
    breaks: "close() releases every reader",
    find: "        if (e.reader) this.#release(e.reader);\n      }\n    });",
    put: "      }\n    });",
    kills: [/^T17 close\(\)/],
  },
  {
    name: "build-not-aborted-at-leave",
    breaks: "close() aborts a factory under way, and its late result is released",
    find: "        if (e.building) this.#finish(e.building, true);\n",
    put: "",
    kills: [/^T17 close\(\)/],
  },
  {
    name: "readers-unbounded",
    breaks: "a session keeps at most `labels` readers",
    find: "    if (this.#entries.size >= this.#limits.labels) return void this.#dropped++;\n",
    put: "",
    kills: [/^T17 bounds: a session keeps at most/],
  },
];

const work = mkdtempSync(join(tmpdir(), "feed-mutants-"));
process.on("exit", () => rmSync(work, { recursive: true, force: true }));

let running = 0;
const waiting = [];
const slot = () => (running < 6 ? (running++, Promise.resolve()) : new Promise((go) => waiting.push(go)));
const release = () => {
  const next = waiting.shift();
  if (next) next();
  else running--;
};

/** Run the test file against `text` as feed.ts. Resolves with the exit code and the tests by outcome. */
async function run(name, text) {
  await slot();
  try {
    const dir = join(work, name);
    mkdirSync(dir);
    for (const f of [TEST, ...BESIDE]) copyFileSync(join(here, f), join(dir, f));
    writeFileSync(join(dir, "feed.ts"), text);
    const env = { ...process.env };
    delete env.NODE_TEST_CONTEXT; // or the child would report to a parent runner that is not there
    const child = spawn(process.execPath, ["--test", "--test-reporter=tap", TEST], { cwd: dir, env, stdio: ["ignore", "pipe", "pipe"] });
    let out = "";
    child.stdout.on("data", (d) => (out += d));
    child.stderr.on("data", (d) => (out += d));
    const code = await new Promise((done) => child.on("close", done));
    const failed = [];
    const passed = [];
    for (const m of out.matchAll(/^(not ok|ok) \d+ - (.*)$/gm)) (m[1] === "ok" ? passed : failed).push(m[2]);
    return { code, failed, passed, out };
  } finally {
    release();
  }
}

function mutate(m) {
  const n = source.split(m.find).length - 1;
  return n === 1 ? source.replace(m.find, () => m.put) : new Error(`${m.name}: the text to change occurs ${n} times in feed.ts, not once`);
}

// Everything is started now and runs six at a time; each test below awaits its own.
const control = run("control", source);
const runs = new Map(MUTANTS.map((m) => [m.name, (async () => {
  const text = mutate(m);
  return text instanceof Error ? text : run(m.name, text);
})()]));

test("control: the unchanged module passes the file in the copy", async () => {
  const r = await control;
  assert.equal(r.code, 0, r.out.slice(-2000));
  assert.deepEqual(r.failed, []);
  assert.ok(r.passed.length >= 20, `${r.passed.length} tests ran`);
  assert.equal(new Set(MUTANTS.map((m) => m.name)).size, MUTANTS.length, "mutant names are distinct");
  console.log(`# feed mutants: control passed ${r.passed.length} tests; ${MUTANTS.length} mutants`);
});

for (const m of MUTANTS) {
  test(`mutant ${m.name}: ${m.breaks}`, async () => {
    const r = await runs.get(m.name);
    if (r instanceof Error) throw r;
    assert.notEqual(r.code, 0, "the mutant passed every test");
    for (const k of m.kills) assert.ok(r.failed.some((f) => k.test(f)), `not failed: ${k}; failed were ${JSON.stringify(r.failed)}`);
    console.log(`# mutant ${m.name}: ${r.failed.length} tests fail`);
  });
}
