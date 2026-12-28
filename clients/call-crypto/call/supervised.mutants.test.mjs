// Each guarantee of call/supervised.ts, a change to the module that breaks it, and the tests of
// call/supervised.test.ts that must then fail (reconnect r3 §6: "every test names what must make it
// fail"). The method is feed.mutants.test.mjs's: one place of the module's text is changed, the copy
// is run against an unchanged copy of the test file, and the tests named in `kills` must be among
// the failures. The unchanged module must pass everything. A `find` text that no longer occurs
// exactly once fails its test.
//
// Not in the list, because one change cannot show them: the guards that stand twice. The readers are
// taken offline at a handoff by the core's own `cut()` and again by `Readers.install`; a round the
// stop cancelled is noticed by `current()` and again by what `Pacing.install` answers; an ended call
// is found before the step and again in `#tick`; after Leave the closed `Pacing` starts nothing either; a lost connection's feed is closed with it and
// fenced again by `Readers.cut`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const source = readFileSync(join(here, "supervised.ts"), "utf8");
const TEST = "supervised.test.ts";
/** What supervised.ts imports at run time, and what those import. */
const BESIDE = ["dial.ts", "feed.ts", "pacing.ts", "relay-config.ts", "invite.ts", "b58.ts"];

/** name, the guarantee it breaks, the one place changed, the tests that must fail. */
const MUTANTS = [
  {
    name: "end-by-promise-only",
    breaks: "the end is a synchronous read, not a promise callback (T1)",
    find: "    return l.line?.transport.ended() ?? l.heard;",
    put: "    return l.heard;",
    kills: [/^T1 a transport/, /^T1 the end is read again/],
  },
  {
    name: "synced-is-usable",
    breaks: "D3: a synced feed alone does not make a candidate usable",
    find: "if (usable(a.line.transport, a.line.feed)) this",
    put: "if (a.line.feed.synced) this",
    kills: [/^D3 a candidate/],
  },
  {
    name: "sync-not-watched",
    breaks: "a feed that becomes synced is looked at",
    find: "      feed.adopt(stream.onSynced(look));\n",
    put: "",
    kills: [/^D3 a candidate/],
  },
  {
    name: "change-not-watched",
    breaks: "what the transport says of itself is looked at",
    find: "unwatch: transport.onChange(look)",
    put: "unwatch: () => {}",
    kills: [/^D3 a candidate/],
  },
  {
    name: "no-limit",
    breaks: "D1: an attempt ends at 10 s",
    find: "    if (this.#ports.now() >= a.deadline) return this.#attemptOver(a, \"lost\");\n",
    put: "",
    kills: [/^T13 a dial unresolved/, /^T13 a candidate that is not usable/],
  },
  {
    name: "limit-not-armed",
    breaks: "the limit has a wake of its own",
    find: "[a?.deadline, a?.giveUpAt,",
    put: "[a?.giveUpAt,",
    kills: [/^T13 a dial unresolved/],
  },
  {
    name: "late-success-kept",
    breaks: "a dial that resolves after its attempt's outcome is closed",
    find: "    if (d.ok && a.line === undefined) quiet(() => d.transport.close());\n",
    put: "",
    kills: [/^T13 a dial unresolved/, /^T16 Leave during/],
  },
  {
    name: "no-abort",
    breaks: "an attempt's end aborts its dial",
    find: "    l.abort.abort();\n",
    put: "",
    kills: [/^T13 a dial unresolved/, /^T16 Leave during/],
  },
  {
    name: "ends-kept",
    breaks: "an attempt's end closes its input and output",
    find: "    quiet(() => l.ends.close());\n",
    put: "",
    kills: [/^T1 a transport/, /^T13 a dial unresolved/],
  },
  {
    name: "ends-before-session",
    breaks: "the session is let go of before its input and output",
    find: "quiet(() => line.transport.close());",
    put: "quiet(() => (l.ends.close(), line.transport.close()));",
    kills: [/^T10 on a loss/],
  },
  {
    name: "failure-not-charged",
    breaks: "a failed round is a charge",
    find: "if (r.failed) this.#pacing.fail(r.id);\n      else this.#pacing.abandon(r.id);",
    put: "this.#pacing.abandon(r.id);",
    kills: [/^T1 a transport/, /^T11 every dial fails/],
  },
  {
    name: "own-abandon-charged",
    breaks: "D4: giving up here is not the relay's failure",
    find: "      if (r.failed) this",
    put: "      if (r.failed || true) this",
    kills: [/^T14 an attempt stands/],
  },
  {
    name: "answer-not-paced",
    breaks: "a typed answer reaches the pacing in its round",
    find: "      this.#pacing.answer(r.id, cause);\n",
    put: "",
    kills: [/^T1 the end is read again/, /^T11 a round tries each relay/],
  },
  {
    name: "kept-not-said",
    breaks: "§4.4: a failed handoff says the connection was kept",
    find: "      this.#kept = this.#conn !== undefined;\n",
    put: "",
    kills: [/^T7 a handoff that fails/],
  },
  {
    name: "old-not-closed",
    breaks: "after an install the old connection is closed",
    find: "    if (a !== undefined) this.#release(a);\n",
    put: "",
    kills: [/^T7 a handoff that succeeds/],
  },
  {
    name: "old-closed-first",
    breaks: "the old connection serves until the new one is installed",
    find: "    const a = this.#conn;\n",
    put: "    const a = this.#conn;\n    if (a !== undefined) this.#release(a);\n",
    kills: [/^T7 a handoff that succeeds/],
  },
  {
    name: "readers-not-installed",
    breaks: "§4.4: every reader is reconciled from the new set",
    find: "    this.#readers.install(b.line!.feed);\n",
    put: "",
    kills: [/^T7 a handoff that succeeds/, /^T10 on a loss/],
  },
  {
    name: "readers-not-cut",
    breaks: "§4.3: a loss takes every reader offline in its step",
    find: "    this.#readers.cut();\n  }\n",
    put: "  }\n",
    kills: [/^T10 on a loss/, /^feed loss: a feed that ends/],
  },
  {
    name: "own-label-read",
    breaks: "the own label gets no reader here",
    find: "skip: (label) => label === p.label",
    put: "skip: () => false",
    kills: [/^T10 on a loss/],
  },
  {
    name: "feed-end-ignored",
    breaks: "F5: a feed that is over is a loss",
    find: "cause === undefined && feed.ended === undefined && transport",
    put: "cause === undefined && transport",
    kills: [/^feed loss: a feed that ends/],
  },
  {
    name: "discovery-ignored",
    breaks: "D3: discovery that is lost is a loss",
    find: "feed.ended === undefined && transport.discovering()) return;",
    put: "feed.ended === undefined) return;",
    kills: [/^feed loss: a feed that ends/, /^feed loss: a typed close/],
  },
  {
    name: "cause-not-awaited",
    breaks: "a typed close shortly after the streams fail is the cause",
    find: "    return now >= l.giveUpAt;",
    put: "    return true;",
    kills: [/^feed loss: a typed close/],
  },
  {
    name: "cause-awaited-for-ever",
    breaks: "the wait for the cause ends after 100 ms",
    find: "    return now >= l.giveUpAt;",
    put: "    return false;",
    kills: [/^feed loss: a feed that ends/],
  },
  {
    name: "cause-wait-not-armed",
    breaks: "the wait for the cause has a wake of its own",
    find: "a?.giveUpAt, this.#dying?.giveUpAt]",
    put: "a?.giveUpAt]",
    kills: [/^feed loss: a feed that ends/],
  },
  {
    name: "round-before-settled",
    breaks: "no round starts while a loss waits for its cause",
    find: "this.#round !== undefined || this.#dying !== undefined || this.#candidate()",
    put: "this.#round !== undefined || this.#candidate()",
    kills: [/^feed loss: a typed close/],
  },
  {
    name: "loss-not-settled-first",
    breaks: "a replacement that installs ends the wait for the cause",
    find: "    if (this.#dying !== undefined) this.#explainLoss(this.#dying, \"lost\");\n",
    put: "",
    kills: [/^feed loss: a replacement/],
  },
  {
    name: "loss-not-charged",
    breaks: "P3: a loss reaches the pacing",
    find: "    this.#pacing.lost(c.round);\n",
    put: "",
    kills: [/^T3 a drop/, /^T11 a connection lost after 29 s/, /^the loss is paced .* 29 950/, /^the loss is paced .* 1 770 000/, /^§4.4 the connection is lost/],
  },
  {
    name: "loss-recorded-with-its-cause",
    breaks: "the loss is the pacing's at the instant it occurs, not when its cause is known (review of S6)",
    find: "    this.#pacing.lost(c.round);\n",
    put: "    const settle = this.#pacing.explain.bind(this.#pacing);\n    this.#pacing.explain = (r, why) => (this.#pacing.lost(r), settle(r, why));\n",
    kills: [/^the loss is paced .* 29 950/, /^the loss is paced .* 1 770 000/, /^the loss is paced .* the retry's delay/, /^§4.4 the connection is lost/],
  },
  {
    name: "cause-not-paced",
    breaks: "a cause heard after the loss reaches the pacing",
    find: "    this.#pacing.explain(c.round, cause);\n",
    put: "",
    kills: [/^feed loss: a typed close/, /^the loss is paced .* the retry's delay/, /^§4.4 the connection is lost/],
  },
  {
    name: "late-cause-shown-last",
    breaks: "the failure of an attempt since the loss is the later news",
    find: "    this.#cause ??= cause;\n",
    put: "    this.#cause = cause;\n",
    kills: [/^§4.4 the connection is lost/],
  },
  {
    name: "earlier-cause-shown",
    breaks: "a loss does not show the cause of an earlier handoff",
    find: "    this.#cause = undefined;\n    this.#dying = c;\n",
    put: "    this.#dying = c;\n",
    kills: [/^a loss whose cause is awaited/],
  },
  {
    name: "ended-connection-current-for-the-call",
    breaks: "an end that has come is found before the call is applied, whichever is heard of first",
    find: "          this.#watchConnection();\n",
    put: "          next();\n          this.#watchConnection();\n          next = () => {};\n",
    kills: [/^§4.4 the replacement's refusal/],
  },
  {
    name: "handoff-advances-before-the-cause",
    breaks: "P7: a cause that can be read is read before a failed handoff goes on to the next relay",
    find: "          this.#watchDying();\n          next();\n",
    put: "          next();\n          this.#watchDying();\n",
    kills: [/^P7 a handoff fails/],
  },
  {
    name: "stop-not-armed-in-the-wait",
    breaks: "P5: the stop has a wake of its own while a loss waits for its cause",
    find: "    else if (v.state === \"waiting\") monotonic.push(v.windowEndsAt);\n",
    put: "",
    kills: [/^the loss is paced .* 1 770 000/],
  },
  {
    name: "retry-told-too-soon",
    breaks: "the page is told of no round before the wait is over",
    find: "Math.max(pacing.eligibleAt, this.#dying?.giveUpAt ?? 0)",
    put: "pacing.eligibleAt",
    kills: [/^feed loss: a typed close/],
  },
  {
    name: "stop-not-seen",
    breaks: "P5: the stop cancels the outstanding attempt",
    find: "if (r !== undefined && !this.#pacing.current(r.id)) this",
    put: "if (false && r !== undefined) this",
    kills: [/^the stop:/],
  },
  {
    name: "dropped-round-held",
    breaks: "a cancelled round's attempt is let go of",
    find: "    if (r.attempt !== undefined) this.#release(r.attempt);\n",
    put: "",
    kills: [/^the stop:/],
  },
  {
    name: "pause-not-handled",
    breaks: "the pause step is acknowledged",
    find: "    this.#pacing.pauseHandled();\n",
    put: "",
    kills: [/^T11 every dial fails/, /^the stop:/],
  },
  {
    name: "no-wake",
    breaks: "the pacing's wake is armed",
    find: "monotonic.push(v.wakeAt);",
    put: "monotonic.push(null);",
    kills: [/^T3 a drop/, /^T11 with no hint/],
  },
  {
    name: "opens-not-counted",
    breaks: "the adapter's transports are counted",
    find: "opened: () => this.#pacing.opened(r.id, address)",
    put: "opened: () => {}",
    kills: [/^T11 round ids/],
  },
  {
    name: "call-end-ignored",
    breaks: "A1: the call's end ends the session",
    find: "if (end === null || now < end) return false;",
    put: "if (end === null || now < Infinity) return false;",
    kills: [/^T14 the call's end/],
  },
  {
    name: "call-end-not-armed",
    breaks: "the call's end has a wake of its own",
    find: "const wall = [this.#p.admission.snapshot(sec).callEndsAt, ",
    put: "const wall = [",
    kills: [/^T14 the call's end/],
  },
  {
    name: "own-revision-ignored",
    breaks: "D4: an attempt whose revision expired is not installed",
    find: "    if (!this.#presentable(a, this.#ports.nowSec())) return this.#attemptOver(a);\n",
    put: "",
    kills: [/^T14 an attempt stands/],
  },
  {
    name: "fenced-on-newest",
    breaks: "A2: an attempt is fenced on its own revision, not on the newest",
    find: "if (!this.#presentable(a, this.#ports.nowSec())) return",
    put: "if (this.#candidate()?.rev !== a.rev) return",
    kills: [/^T14 an attempt stands/],
  },
  {
    name: "refused-revision-redialed",
    breaks: "P7: a revision a relay called expired is not presented again",
    find: "      if (cause === \"expired\") this.#expired.add(a.rev);\n",
    put: "",
    kills: [/^T14 a relay that says expired/],
  },
  {
    name: "expiry-of-connection-ignored",
    breaks: "A2: the connection's own revision ends it",
    find: "this.#ended(l) ?? (this.#ports.nowSec() >= l.expiresAt ? \"expired\" : undefined)",
    put: "this.#ended(l)",
    kills: [/^T14 the connection's own revision/],
  },
  {
    name: "another-relay-ends-it",
    breaks: "a handoff answered with expired leaves the connection, though it presented the same revision",
    find: "this.#ports.nowSec() >= l.expiresAt ?",
    put: "!this.#presentable(l, this.#ports.nowSec()) ?",
    kills: [/^T7 a handoff that fails/],
  },
  {
    name: "expiry-not-armed",
    breaks: "the connection's expiry has a wake of its own",
    find: "this.#conn?.expiresAt, this.#dying",
    put: "this.#dying",
    kills: [/^T14 the connection's own revision/],
  },
  {
    name: "not-admitted",
    breaks: "A3: an installed grant becomes the active one",
    find: "    this.#p.admission.admitted(b.rev);\n",
    put: "",
    kills: [/^T14 the connection's own revision/, /^T14 an install makes/],
  },
  {
    name: "newest-admitted",
    breaks: "A3: what becomes active is the grant that was presented, not the newest",
    find: "this.#p.admission.admitted(b.rev);",
    put: "this.#p.admission.admitted(this.#candidate()?.rev ?? b.rev);",
    kills: [/^T14 an attempt stands/, /^T14 an install makes/],
  },
  {
    name: "admitted-too-soon",
    breaks: "A3: only an install promotes a revision",
    find: "    r.attempt = a;\n",
    put: "    r.attempt = a;\n    this.#p.admission.admitted(a.rev);\n",
    kills: [/^T1 a transport/],
  },
  {
    name: "round-without-admission",
    breaks: "A5: no round starts with nothing to present",
    find: " || this.#candidate() === undefined) return;\n    const b",
    put: ") return;\n    const b",
    kills: [/^T14 an attempt stands/],
  },
  {
    name: "click-without-admission",
    breaks: "§4.10: with no usable replacement the button does nothing",
    find: "if (this.#candidate() !== undefined) this.#pacing.click();",
    put: "this.#pacing.click();",
    kills: [/^T14 with no usable replacement/],
  },
  {
    name: "every-change-a-hint",
    breaks: "A4: only a new revision is a hint",
    find: "    if (rev === this.#seenRev) return;\n",
    put: "",
    kills: [/^T14 a new revision while disconnected/],
  },
  {
    name: "no-hint",
    breaks: "A4: a new revision while disconnected is a hint",
    find: "this.#pacing.request(\"admission\")",
    put: "void 0",
    kills: [/^T14 a new revision while disconnected/],
  },
  {
    name: "paste-dials-while-healthy",
    breaks: "a paste while healthy asks for nothing in S6",
    find: "if (rev !== undefined && this.#conn === undefined) this",
    put: "if (rev !== undefined) this",
    kills: [/^T14 the connection's own revision/],
  },
  {
    name: "listener-kept",
    breaks: "P8: the admission listener goes with the session",
    find: "    this.#offAdmission?.();\n",
    put: "",
    kills: [/^T14 the call's end/, /^T16 Leave during/],
  },
  {
    name: "readers-kept",
    breaks: "Leave releases the readers",
    find: "    this.#readers.close();\n",
    put: "",
    kills: [/^T16 Leave during/],
  },
  {
    name: "links-kept",
    breaks: "Leave lets go of every attempt and connection",
    find: "    for (const l of links) if (l !== undefined) this.#release(l);\n",
    put: "",
    kills: [/^T16 Leave during/],
  },
  {
    name: "alive-after-leave",
    breaks: "a session that is over takes no call",
    find: "    if (this.#over !== undefined) return true;\n",
    put: "",
    kills: [/^nothing happens before Join/],
  },
  {
    name: "steps-nested",
    breaks: "a call from inside a step waits for it",
    find: "    if (this.#busy) return;\n",
    put: "",
    kills: [/^T16 Leave from inside/],
  },
  {
    name: "listener-throws",
    breaks: "what the page's listener throws reaches nobody",
    find: "quiet(() => this.#tell(v));",
    put: "this.#tell(v);",
    kills: [/^T16 a listener or a reader/],
  },
  {
    name: "joined-twice",
    breaks: "Join is once",
    find: "      if (this.#joined) return;\n",
    put: "",
    kills: [/^nothing happens before Join/],
  },
  {
    name: "token-told",
    breaks: "T18: the page is told no token",
    find: "    r.attempt = a;\n",
    put: "    r.attempt = a;\n    this.#cause = g.token as Cause;\n",
    kills: [/^T18 no state/],
  },
];

const work = mkdtempSync(join(tmpdir(), "supervised-mutants-"));
process.on("exit", () => rmSync(work, { recursive: true, force: true }));

let running = 0;
const waiting = [];
const slot = () => (running < 6 ? (running++, Promise.resolve()) : new Promise((go) => waiting.push(go)));
const release = () => {
  const next = waiting.shift();
  if (next) next();
  else running--;
};

/** Run the test file against `text` as supervised.ts. Resolves with the exit code and the tests by outcome. */
async function run(name, text) {
  await slot();
  try {
    const dir = join(work, name);
    mkdirSync(dir);
    for (const f of [TEST, ...BESIDE]) copyFileSync(join(here, f), join(dir, f));
    writeFileSync(join(dir, "supervised.ts"), text);
    const env = { ...process.env };
    delete env.NODE_TEST_CONTEXT; // or the child would report to a parent runner that is not there
    const child = spawn(process.execPath, ["--test", "--test-reporter=tap", TEST], { cwd: dir, env, stdio: ["ignore", "pipe", "pipe"] });
    let out = "";
    child.stdout.on("data", (d) => (out += d));
    child.stderr.on("data", (d) => (out += d));
    // A change that makes the core spin is stopped by the test's own clock; this is for one that is not.
    const limit = setTimeout(() => child.kill("SIGKILL"), 60_000);
    const code = await new Promise((done) => child.on("close", done));
    clearTimeout(limit);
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
  return n === 1 ? source.replace(m.find, () => m.put) : new Error(`${m.name}: the text to change occurs ${n} times in supervised.ts, not once`);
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
  assert.ok(r.passed.length >= 32, `${r.passed.length} tests ran`);
  assert.equal(new Set(MUTANTS.map((m) => m.name)).size, MUTANTS.length, "mutant names are distinct");
  console.log(`# supervised mutants: control passed ${r.passed.length} tests; ${MUTANTS.length} mutants`);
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
