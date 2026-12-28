// Each guarantee of call/pacing.ts, a change to the module that breaks it, and the tests that must
// then fail (reconnect r3 §6: "every test names what must make it fail").
//
// For every entry of MUTANTS the module's text is changed in exactly one place, the changed copy is
// put beside unchanged copies of pacing.test.ts and pacing.random.test.ts in a temporary directory,
// and both files are run there. The mutant must make the run fail, the tests named in `kills` must
// be among the failures. Whether the randomized oracle also notices (`oracle`), and whether the
// adversary test fails (`adversary`: a window with more than 83 automatic rounds, a round after the
// stop, or P4's case no longer giving exactly 83), is recorded per mutant and checked both ways. The
// third test of the random file, the adversaries against the budget, is named in `kills` like any
// other. The unchanged module is run the same way first and must pass everything.
// A `find` text that no longer occurs exactly once fails its test: the list cannot rot silently.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const source = readFileSync(join(here, "pacing.ts"), "utf8");
const TESTS = ["pacing.test.ts", "pacing.random.test.ts"];
const ORACLE = /^pacing: random calls and clock moves/;
const ADVERSARY = /^pacing: no adversary/;

/** name, the guarantee it breaks, the one place changed, the deterministic tests that must fail. */
const MUTANTS = [
  // ---- F2: the failure count ----
  {
    name: "count-unchanged-by-short-loss",
    breaks: "a connection lost within 30 s is a charge (the flap that gave 116 rounds)",
    find: "    } else {\n      this.#charge(o, now);\n    }",
    put: "    } else {\n      this.#retry = { first: null, from: now, j: JITTER_MIN, exp: 0 };\n    }",
    // 116 rounds before the budget; with it the count stays at 83 and the times and the count give it away.
    kills: [/^T11 every round installs and the connection drops at once/, /^T11 flaps of any length/],
    oracle: true,
    adversary: true,
  },
  {
    name: "count-unchanged-by-short-loss-of-a-handoff-connection",
    breaks: "a replacement connection lost within 30 s is a charge even with no outage open",
    find: "      else this.#charge(o, now);",
    put: '      else this.#retry = { first: "loss", from: now };',
    kills: [/^handoff: B replaces A/],
    oracle: true,
  },
  {
    name: "count-unchanged-by-failed-round",
    breaks: "every failed round increments the failure count",
    find: "    this.#retry = { first: null, from: now, j, exp: o.failures };\n    o.failures++;",
    put: "    this.#retry = { first: null, from: now, j, exp: o.failures };",
    kills: [/^T11 every round fails at once/, /^T11 timer alone, maximum jitter/],
    oracle: true,
    adversary: true,
  },
  {
    name: "exponent-counts-the-failure-itself",
    breaks: "n is 0 for the first delay (starts at 0, 2, 4, 6, 8, 12)",
    find: "    this.#retry = { first: null, from: now, j, exp: o.failures };\n    o.failures++;",
    put: "    o.failures++;\n    this.#retry = { first: null, from: now, j, exp: o.failures };",
    kills: [/^T11 every round fails at once/],
    oracle: true,
    adversary: true,
  },
  {
    name: "outage-ends-at-install",
    breaks: "an outage ends only after 30 s installed; an install alone resets nothing",
    find: "    this.#conn = { id: round, installedAt: now };",
    put: "    this.#conn = { id: round, installedAt: now };\n    this.#outage = null;",
    kills: [/^T11 every round installs and the connection drops at once/, /^T11 a connection lost after 29 s/],
    oracle: true,
    adversary: true,
  },
  {
    name: "stable-only-after-30-s",
    breaks: "a connection is stable at exactly 30 s",
    find: "    if (stableAt <= now) this.#outage = null;",
    put: "    if (stableAt < now) this.#outage = null;",
    kills: [/^T11 a connection lost after 29 s/, /^T11 a connection is stable from 30 s on/],
    oracle: true,
  },
  {
    name: "failed-handoff-charged",
    breaks: "a failed handoff keeps the connection and charges nothing",
    find: "    if (o !== null && this.#conn === null) {\n      if (l.slow) o.slow = true;",
    put: "    if (o !== null) {\n      if (l.slow) o.slow = true;",
    kills: [/^handoff: while an outage is still open/],
    oracle: true,
  },
  // ---- P1: floors nothing lowers ----
  {
    name: "hint-floor-fast-2-s",
    breaks: "a hint cannot start a round before 5 s since the last start",
    find: "export const HINT_FLOOR_MS = { fast: 5_000, slow: 30_000 } as const;",
    put: "export const HINT_FLOOR_MS = { fast: 2_000, slow: 30_000 } as const;",
    kills: [/^T11 every round fails at once/, /^P1 a hint moves the round down to 5 s/],
    oracle: true,
    adversary: true,
  },
  {
    name: "hint-floor-slow-5-s",
    breaks: "in the slow tier a hint cannot start a round before 30 s since the last start",
    find: "export const HINT_FLOOR_MS = { fast: 5_000, slow: 30_000 } as const;",
    put: "export const HINT_FLOOR_MS = { fast: 5_000, slow: 5_000 } as const;",
    kills: [/^T11 every round fails at once/, /^P1 in the slow tier a hint/],
    oracle: true,
    adversary: true,
  },
  {
    name: "click-floor-slow-2-s",
    breaks: "in the slow tier a click cannot start a round before 10 s since the last start",
    find: "export const CLICK_FLOOR_MS = { fast: 2_000, slow: 10_000 } as const;",
    put: "export const CLICK_FLOOR_MS = { fast: 2_000, slow: 2_000 } as const;",
    kills: [/^P1 in the slow tier a hint/, /^T11 a click every second/],
    oracle: true,
  },
  {
    name: "hint-resets-failure-count",
    breaks: "a hint never resets the failure count",
    find: "      this.#restart(o, now);\n    }\n    this.#want.hint = true;",
    put: "      this.#restart(o, now);\n    }\n    o.failures = 0;\n    this.#want.hint = true;",
    kills: [/^P1 hints and clicks never change the failure count or the tier/, /^T11 every round fails at once/],
    oracle: true,
    adversary: true,
  },
  {
    name: "hint-resets-tier",
    breaks: "a hint never resets the tier",
    find: "      this.#restart(o, now);\n    }\n    this.#want.hint = true;",
    put: "      this.#restart(o, now);\n    }\n    o.slow = false;\n    this.#want.hint = true;",
    kills: [/^P2 a relay answering refused/],
    oracle: true,
  },
  {
    name: "click-resets-failure-count",
    breaks: "a click never resets the failure count",
    find: "    if (o !== null && o.cut) this.#restart(o, now);\n    this.#want.click = true;",
    put: "    if (o !== null && o.cut) this.#restart(o, now);\n    if (o !== null) o.failures = 0;\n    this.#want.click = true;",
    kills: [/^P1 hints and clicks never change the failure count or the tier/],
    oracle: true,
  },
  {
    name: "second-round-beside-the-first",
    breaks: "at most one round is outstanding",
    find: '    if (this.#live !== null) return { ok: false, why: "round_outstanding" };\n',
    put: "",
    kills: [/^P1 while a round is outstanding/, /^every state: the Reconnect button/],
    oracle: true,
  },
  {
    name: "click-counted-as-automatic",
    breaks: "rounds a click advanced are counted apart",
    find: '    const automatic = trigger !== "click";',
    put: "    const automatic = true;",
    kills: [/^T11 a click every second/, /^P1 a hint moves the round down to 5 s/],
    oracle: true,
  },
  {
    name: "minimum-gap-dropped-for-the-timer",
    breaks: "a timer round starts at least 2 s after the last start",
    find: "    return Math.max(gap, r.from + Math.ceil(",
    put: "    return Math.max(-Infinity, r.from + Math.ceil(",
    kills: [/^T11 every round fails at once/, /^T11 timer alone, minimum jitter/],
    oracle: true,
    adversary: true,
  },
  {
    name: "minimum-gap-dropped-for-the-first-round",
    breaks: "the first round of an outage starts at least 2 s after the last start",
    find: "    if (r.first !== null) return Math.max(gap, r.from);",
    put: "    if (r.first !== null) return r.from;",
    kills: [/^handoff: a first round after a loss still starts at least 2 s/],
    oracle: true,
  },
  {
    name: "jitter-not-held",
    breaks: "the jitter is held to [½, 1]",
    find: "    const j = drawn >= JITTER_MIN ? (drawn <= JITTER_MAX ? drawn : JITTER_MAX) : drawn < JITTER_MIN ? JITTER_MIN : JITTER_MAX;",
    put: "    const j = drawn;",
    kills: [/^T11 the jitter is held to/],
    oracle: true,
  },
  {
    name: "clock-may-step-back",
    breaks: "a clock that steps back cannot bring a round forward",
    find: "    const now = read > this.#now && read <= CLOCK_MAX_MS ? read : this.#now;",
    put: "    const now = read <= CLOCK_MAX_MS ? read : this.#now;",
    kills: [/^P1 a clock that steps back/],
    oracle: true,
  },
  {
    name: "clock-rounded-up",
    breaks: "a fractional clock is rounded down, so a round is never early",
    find: '    const read = typeof raw === "number" ? Math.floor(raw) : NaN;',
    put: '    const read = typeof raw === "number" ? Math.ceil(raw) : NaN;',
    kills: [/^P1 times are whole milliseconds/],
    oracle: true,
  },
  {
    name: "cancelled-round-retried-at-once",
    breaks: "a cancelled round is re-armed at the hint floor, never sooner",
    find: "      this.#retry = null;\n      this.#want.hint = true;\n    }",
    put: '      this.#retry = { first: "loss", from: this.#now };\n    }',
    kills: [/^a round the owner cancelled is not charged/],
    oracle: true,
    adversary: true,
  },
  // ---- P1, P2: the tier ----
  {
    name: "tier-fixed-when-scheduled",
    breaks: "the floor is the one in force when the timer fires",
    find: "    if (o === null || fast < o.startedAt + SLOW_AFTER_MS) return fast;",
    put: "    if (o === null || now < o.startedAt + SLOW_AFTER_MS) return fast;",
    kills: [/^P1 a fast timer that would fire after 120 s/, /^P2 the slow tier begins at exactly 120 s/],
    oracle: true,
  },
  {
    name: "tier-boundary-after-120-s",
    breaks: "a round that would start at exactly 120 s is slow",
    find: "    if (o === null || fast < o.startedAt + SLOW_AFTER_MS) return fast;",
    put: "    if (o === null || fast <= o.startedAt + SLOW_AFTER_MS) return fast;",
    kills: [/^P2 the slow tier begins at exactly 120 s/],
    oracle: true,
  },
  {
    name: "tier-latched-after-120-s",
    breaks: "at exactly 120 s the outage is slow",
    find: "    else if (!o.slow && now - o.startedAt >= SLOW_AFTER_MS) o.slow = true;",
    put: "    else if (!o.slow && now - o.startedAt > SLOW_AFTER_MS) o.slow = true;",
    kills: [/^P2 the slow tier begins at exactly 120 s/],
    oracle: true,
  },
  {
    name: "refusal-forgotten-when-a-later-relay-fails",
    breaks: "a refusal is kept for the round even if a later relay merely failed",
    find: "    if (cause === \"busy\") this.#hold(now);\n    if (cause === \"refused\" || cause === \"incompatible\") {\n      l.slow = true;",
    put: "    if (cause === \"busy\") this.#hold(now);\n    if (cause === \"lost\") {\n      l.slow = false;\n      if (this.#outage !== null) this.#outage.slow = false;\n    }\n    if (cause === \"refused\" || cause === \"incompatible\") {\n      l.slow = true;",
    kills: [/^P2 a relay answering refused/, /^P2 a relay answering incompatible/],
    oracle: true,
  },
  {
    name: "incompatible-not-slow",
    breaks: "incompatible puts the outage on the slow tier at once",
    find: "    if (cause === \"refused\" || cause === \"incompatible\") {\n      l.slow = true;",
    put: "    if (cause === \"refused\") {\n      l.slow = true;",
    kills: [/^P2 a relay answering incompatible/],
    oracle: true,
  },
  {
    name: "typed-refusal-of-a-connection-not-slow",
    breaks: "a connection closed with a typed refusal opens a slow outage",
    find: '    if (cause === "refused" || cause === "incompatible" || (this.#live !== null && this.#live.slow)) o.slow = true;',
    put: "    if (this.#live !== null && this.#live.slow) o.slow = true;",
    kills: [/^P2 a stable connection closed with a typed refusal/],
    oracle: true,
  },
  {
    name: "refusal-of-a-pending-handoff-forgotten-at-the-loss",
    breaks: "a refusal a pending handoff received is kept when the connection is then lost",
    find: '    if (cause === "refused" || cause === "incompatible" || (this.#live !== null && this.#live.slow)) o.slow = true;',
    put: '    if (cause === "refused" || cause === "incompatible") o.slow = true;',
    kills: [/^handoff: a refusal B received before A ended/],
    oracle: true,
  },
  {
    name: "slow-tier-ends-at-install",
    breaks: "the slow tier ends only with the outage",
    find: "    this.#conn = { id: round, installedAt: now };",
    put: "    this.#conn = { id: round, installedAt: now };\n    if (this.#outage !== null) this.#outage.slow = false;",
    kills: [/^P2 the slow tier ends only with the outage/, /^T11 a connection lost after 29 s/],
    oracle: true,
  },
  {
    name: "busy-reply-does-not-hold",
    breaks: "busy holds every trigger for 5 s from the reply",
    find: "    if (cause === \"busy\") this.#hold(now);\n    if (cause === \"refused\" || cause === \"incompatible\") {\n      l.slow = true;",
    put: "    if (cause === \"refused\" || cause === \"incompatible\") {\n      l.slow = true;",
    kills: [/^P2 busy holds the timer, a hint and a click/],
    oracle: true,
  },
  {
    name: "busy-close-does-not-hold",
    breaks: "a connection closed as busy holds the next round for 5 s",
    find: '    if (cause === "busy") this.#hold(now);\n    if (cause === "refused" || cause === "incompatible" || (',
    put: '    if (cause === "refused" || cause === "incompatible" || (',
    kills: [/^P2 a stable connection closed as busy/],
    oracle: true,
  },
  {
    name: "click-ignores-the-busy-hold",
    breaks: "a click cannot lower the busy hold",
    find: "    return Math.max(at, this.#holdUntil, now);",
    put: "    return Math.max(at, click ? -Infinity : this.#holdUntil, now);",
    kills: [/^P2 busy holds the timer, a hint and a click/, /^P2 a stable connection closed as busy/],
    oracle: true,
  },
  {
    name: "second-busy-reply-ignored",
    breaks: "busy holds for 5 s from the reply, the latest one",
    find: "    if (now + BUSY_HOLD_MS > this.#holdUntil) this.#holdUntil = now + BUSY_HOLD_MS;",
    put: "    if (this.#holdUntil <= now) this.#holdUntil = now + BUSY_HOLD_MS;",
    kills: [/^P2 a second busy reply during a hold/],
    oracle: true,
  },
  // ---- P5: the 30-minute stop ----
  {
    name: "stop-discards-an-installed-call",
    breaks: "the stop never discards an installed call",
    find: "      if (this.#conn === null) this.#pause(o);",
    put: "      this.#conn = null;\n      this.#pause(o);",
    kills: [/^T15 an installed but unstable call is kept at the stop/, /^T15 a call installed before the stop that reaches 30 s/],
    oracle: true,
  },
  {
    name: "late-install-accepted",
    breaks: "the stop cancels the outstanding round; a late install is refused",
    find: "      o.cut = true;\n      this.#live = null;",
    put: "      o.cut = true;",
    kills: [/^T15 at 30 minutes/, /^T15 the window is half-open/],
    oracle: true,
  },
  {
    name: "stop-boundary-inclusive",
    breaks: "the window is half-open: an install at exactly 30 minutes is refused",
    find: "    if (!o.cut && o.windowEndsAt <= now && o.windowEndsAt <= stableAt) {",
    put: "    if (!o.cut && o.windowEndsAt < now && o.windowEndsAt <= stableAt) {",
    kills: [/^T15 the window is half-open/, /^T15 at 30 minutes/],
    oracle: true,
    adversary: true,
  },
  {
    name: "stop-missed-by-a-slept-timer",
    breaks: "the stop is applied before any work on a wake, even if its timer slept",
    find: "    if (!o.cut && o.windowEndsAt <= now && o.windowEndsAt <= stableAt) {",
    put: "    if (!o.cut && o.windowEndsAt <= now && now < o.windowEndsAt + 60_000 && o.windowEndsAt <= stableAt) {",
    kills: [/^T15 the stop is applied before any work on a wake/],
    oracle: true,
  },
  {
    name: "online-restarts-after-the-stop",
    breaks: "online never restarts dialing after the stop",
    find: '      if (hint !== "visible") return;',
    put: '      if (hint === "admission") return;',
    kills: [/^T15 at 30 minutes/, /^every state: the Reconnect button/],
    oracle: true,
    adversary: true,
  },
  {
    name: "admission-restarts-after-the-stop",
    breaks: "a changed admission never restarts dialing after the stop",
    find: '      if (hint !== "visible") return;',
    put: '      if (hint === "online") return;',
    kills: [/^T15 at 30 minutes/, /^every state: the Reconnect button/],
    oracle: true,
    adversary: true,
  },
  {
    name: "unstable-call-lost-after-the-stop-is-retried",
    breaks: "a call kept by the stop that fails before it is stable pauses at once",
    find: "    } else if (o.cut) {",
    put: "    } else if (o.cut && o.paused) {",
    kills: [/^T15 an installed but unstable call is kept at the stop/],
    oracle: true,
    adversary: true,
  },
  {
    name: "hint-acts-on-a-call-the-stop-kept",
    breaks: "after the stop no hint starts a round, also while a call is installed",
    find: '      if (hint === "admission" && !(o !== null && o.cut)) this.#want.hint = true;',
    put: '      if (hint === "admission") this.#want.hint = true;',
    kills: [/^T15 an installed but unstable call is kept at the stop/],
    oracle: true,
  },
  {
    name: "restart-forgets-the-last-start",
    breaks: "the first round of a new window still obeys its floor (a click 10 s, visibility 30 s)",
    find: "    o.cut = false;\n    o.paused = false;",
    put: "    o.cut = false;\n    this.#lastStart = -Infinity;\n    o.paused = false;",
    kills: [/^T15 a click after the stop starts a new 30-minute window/, /^T15 the tab becoming visible after the stop/],
    oracle: true,
  },
  {
    name: "restart-resets-the-tier",
    breaks: "a new window is in the same outage: the slow tier stays",
    find: "    o.cut = false;\n    o.paused = false;",
    put: "    o.cut = false;\n    o.slow = false;\n    o.startedAt = now;\n    o.paused = false;",
    kills: [/^T15 a click after the stop starts a new 30-minute window/, /^T15 a new window is slow throughout/],
    oracle: true,
  },
  // ---- connections, counts ----
  {
    name: "close-of-a-replaced-connection-accepted",
    breaks: "a late close of a replaced connection is ignored",
    find: "    if (this.#closed || c === null || c.id !== round) return false;",
    put: "    if (this.#closed || c === null) return false;",
    kills: [/^handoff: B replaces A/],
    oracle: true,
  },
  {
    name: "online-acts-while-connected",
    breaks: "while connected only an admission request asks for a round",
    find: '      if (hint === "admission" && !(o !== null && o.cut)) this.#want.hint = true;',
    put: "      if (!(o !== null && o.cut)) this.#want.hint = true;",
    kills: [/^handoff: only an admission request acts while connected/, /^every state: the Reconnect button/],
    oracle: true,
  },
  {
    name: "address-dialed-twice-in-a-round",
    breaks: "a round makes at most one port call per address, in order",
    find: "    if (!Number.isInteger(address) || address <= l.lastAddress || address >= this.#addresses) return false;",
    put: "    if (!Number.isInteger(address) || address < 0 || address >= this.#addresses) return false;",
    kills: [/^T11 a round dials each configured address at most once/],
    oracle: true,
  },
  {
    name: "third-open-accounted",
    breaks: "more than one hedge per port call is counted as unaccounted",
    find: "    if (l === null || n === undefined || n >= OPENS_PER_DIAL_MAX) this.#unaccounted++;",
    put: "    if (l === null || n === undefined) this.#unaccounted++;",
    kills: [/^T11 a round dials each configured address at most once/],
    oracle: true,
  },
  {
    name: "join-twice",
    breaks: "Join is once",
    find: "    if (this.#closed || this.#joined) return false;",
    put: "    if (this.#closed) return false;",
    kills: [/^Join opens the outage/],
    oracle: true,
  },
  // ---- the review of 7c63afd5 (2026-12-27-reconnect-s1-pacing-review.md) ----
  {
    name: "short-loss-after-the-stop-not-counted",
    breaks: "a call the stop kept and then lost before 30 s is a failure of the outage (review P1)",
    find: "      o.failures++;\n      this.#pause(o);",
    put: "      this.#pause(o);",
    kills: [/^T15 a call the stop kept and then lost before 30 s is counted/, /^T15 an installed but unstable call is kept at the stop/, /^T11 flaps of any length/],
    oracle: true,
  },
  {
    name: "short-loss-after-the-stop-draws-jitter",
    breaks: "a loss after the stop schedules nothing, so it draws no jitter",
    find: "      o.failures++;\n      this.#pause(o);",
    put: "      this.#charge(o, now);\n      this.#pause(o);",
    kills: [/^T15 a call the stop kept and then lost before 30 s is counted/, /^T11 flaps of any length/],
    // The retry it arms is dropped two lines later; only the draw shows, and the oracle cannot see draws.
    oracle: false,
  },
  {
    name: "cancelled-handoff-keeps-the-retry-of-the-loss",
    breaks: "cancelling the round that was pending when the connection ended drops the retry the loss armed (review P1)",
    find: "      this.#retry = null;\n      this.#want.hint = true;",
    put: "      this.#want.hint = true;",
    kills: [/^handoff: A ends while B is pending and B is then cancelled/],
    oracle: true,
  },
  {
    name: "stability-not-projected",
    breaks: "a request queued on a connection is offered at the instant the connection becomes stable (review P1)",
    find: '    if (at >= stableAt && stableAt < o.windowEndsAt) return Math.max(stableAt, this.#at("fast", now, hint, click, rationed));\n',
    put: "",
    kills: [/^handoff: a click the slow floor holds past the stop is offered/, /^handoff: an admission request the slow tier holds to 58 s/, /^handoff: a click whose fast floor lands after/],
    oracle: true,
  },
  {
    name: "queued-click-hidden-when-its-floor-is-past-the-old-stop",
    breaks: "a queued click is offered although its time is past the end of a window that stability ends first (the reviewer's surviving mutant)",
    find: "    return o.windowEndsAt <= at && o.windowEndsAt <= stableAt ? null : at;",
    put: "    return o.windowEndsAt <= at ? null : at;",
    kills: [/^handoff: a click whose fast floor lands after the old window's end/],
    // Needs a connection that becomes stable within 2 s of the stop and a round started in between:
    // the generator does not aim there.
    oracle: false,
  },
  {
    name: "stability-wins-the-tie-with-the-stop",
    breaks: "the stop is applied first when it and stability fall on the same millisecond (the reviewer's surviving mutant; decided P2)",
    find: "    if (!o.cut && o.windowEndsAt <= now && o.windowEndsAt <= stableAt) {",
    put: "    if (!o.cut && o.windowEndsAt <= now && o.windowEndsAt < stableAt) {",
    kills: [/^T15 the stop and a connection's 30 s on the same millisecond/],
    oracle: true,
  },
  {
    name: "stop-advertised-though-the-outage-ends-first",
    breaks: "the stop is a wake only when it will be applied",
    find: " && o.windowEndsAt <= stableAt && (c === null || l !== null) && wakeAt === null",
    put: " && (c === null || l !== null) && wakeAt === null",
    kills: [/^T15 the stop and a connection's 30 s on the same millisecond/],
    oracle: true,
  },
  {
    name: "open-after-leave-ignored",
    breaks: "every transport constructor is counted, also one reported after Leave (the reviewer's surviving mutant)",
    find: "    this.#advance();\n    this.#opens++;",
    put: "    this.#advance();\n    if (this.#closed) return;\n    this.#opens++;",
    kills: [/^T11 a transport constructed after Leave/],
    oracle: true,
  },
  {
    name: "round-begins-before-the-pause-is-handled",
    breaks: "no round begins after a stop without a connection until the owner has handled the pause (review P1)",
    find: '    if (this.#pauseOwed) return { ok: false, why: "pause_unhandled" };\n',
    put: "",
    kills: [/^T15 visibility or a click as the first call after the stop slept/, /^T15 a call the stop kept owes no pause step/, /^every state: the Reconnect button/],
    oracle: true,
  },
  {
    name: "restart-forgives-the-pause",
    breaks: "the pause is owed also when the call that found the stop started the new window",
    find: "    o.cut = false;\n    o.paused = false;",
    put: "    o.cut = false;\n    this.#pauseOwed = false;\n    o.paused = false;",
    kills: [/^T15 visibility or a click as the first call after the stop slept/],
    oracle: true,
  },
  {
    name: "kept-call-lost-after-the-stop-owes-no-pause",
    breaks: "a call the stop kept that is lost before 30 s is a pause like any other",
    find: "      o.failures++;\n      this.#pause(o);",
    put: "      o.failures++;\n      o.paused = true;",
    kills: [/^T15 a call the stop kept owes no pause step/, /^T15 a call the stop kept and then lost before 30 s is counted/],
    oracle: true,
  },
  // ---- the budget (decided amendment) ----
  {
    name: "automatic-round-spends-nothing",
    breaks: "every automatic start spends a token",
    find: "    if (automatic) this.#credit -= BUDGET_REFILL_MS;\n",
    put: "",
    kills: [/^budget: a relay that holds each connection 30 s/, /^budget: requests for an automatic handoff every second/, /^budget: P4's schedule never waits/, /^pacing: across outages/],
    oracle: true,
  },
  {
    name: "click-round-spends-a-token",
    breaks: "a round a click advanced spends nothing",
    find: "    if (automatic) this.#credit -= BUDGET_REFILL_MS;\n",
    put: "    this.#credit -= BUDGET_REFILL_MS;\n",
    kills: [/^budget: a Reconnect click starts a round at its own floor/],
    oracle: true,
  },
  {
    name: "click-waits-for-a-token",
    breaks: "a click is not held by the budget: it keeps its own floor",
    find: "    if (rationed) at = Math.max(at, now + Math.max(0, BUDGET_REFILL_MS - this.#credit));\n    if (click) at = Math.min(at, this.#lastStart + CLICK_FLOOR_MS[tier]);",
    put: "    if (click) at = Math.min(at, this.#lastStart + CLICK_FLOOR_MS[tier]);\n    if (rationed) at = Math.max(at, now + Math.max(0, BUDGET_REFILL_MS - this.#credit));",
    kills: [/^budget: a Reconnect click starts a round at its own floor/, /^every state: the Reconnect button/],
    oracle: true,
  },
  {
    name: "hint-round-ignores-the-budget",
    breaks: "a round a hint asks for waits for a token, automatic handoffs included",
    find: "    if (hint) at = Math.min(at, this.#lastStart + HINT_FLOOR_MS[tier]);\n    if (rationed) at = Math.max(at, now + Math.max(0, BUDGET_REFILL_MS - this.#credit));",
    put: "    if (rationed) at = Math.max(at, now + Math.max(0, BUDGET_REFILL_MS - this.#credit));\n    if (hint) at = Math.min(at, this.#lastStart + HINT_FLOOR_MS[tier]);",
    kills: [/^budget: requests for an automatic handoff every second/, /^pacing: across outages/],
    oracle: true,
  },
  {
    name: "timer-round-ignores-the-budget",
    breaks: "a timer round, and the first round after a stable loss, wait for a token",
    find: "    if (hint) at = Math.min(at, this.#lastStart + HINT_FLOOR_MS[tier]);\n    if (rationed) at = Math.max(at, now + Math.max(0, BUDGET_REFILL_MS - this.#credit));",
    put: "    if (hint) at = Math.min(at, Math.max(this.#lastStart + HINT_FLOOR_MS[tier], rationed ? now + Math.max(0, BUDGET_REFILL_MS - this.#credit) : -Infinity));",
    kills: [/^budget: a relay that holds each connection 30 s/, /^budget: the view says when the budget is what holds the next round/, /^pacing: across outages/],
    oracle: true,
  },
  {
    name: "budget-of-25-tokens",
    breaks: "the budget starts with 24 tokens: 83 automatic rounds in a half hour, not 84",
    find: "export const BUDGET_TOKENS = 24;",
    put: "export const BUDGET_TOKENS = 25;",
    kills: [/^budget: a relay that holds each connection 30 s/, /^budget: requests for an automatic handoff every second/, /^budget: over 24 hours/, /^pacing: across outages/],
    oracle: true,
  },
  {
    name: "budget-refills-every-29-s",
    breaks: "one token comes back every 30 s",
    find: "export const BUDGET_REFILL_MS = 30_000;",
    put: "export const BUDGET_REFILL_MS = 29_000;",
    kills: [/^budget: a relay that holds each connection 30 s/, /^budget: over 24 hours/, /^pacing: across outages/],
    oracle: true,
  },
  {
    name: "budget-not-capped",
    breaks: "the credit is never more than 24 tokens, however long the call was quiet",
    find: "    this.#credit = Math.min(BUDGET_TOKENS * BUDGET_REFILL_MS, this.#credit + (now - this.#now));",
    put: "    this.#credit = this.#credit + (now - this.#now);",
    kills: [/^budget: requests for an automatic handoff every second/],
    oracle: true,
  },
  {
    name: "budget-refilled-by-a-new-outage",
    breaks: "the budget is the call's: a new outage brings no new credit",
    find: "      o = this.#outage = this.#open(now);",
    put: "      o = this.#outage = this.#open(now);\n      this.#credit = BUDGET_TOKENS * BUDGET_REFILL_MS;",
    kills: [/^budget: a relay that holds each connection 30 s/, /^budget: over 24 hours/, /^pacing: across outages/],
    oracle: true,
  },
  {
    name: "budget-refilled-by-a-new-window",
    breaks: "a new window after the stop brings no new credit",
    find: "    o.cut = false;\n    o.paused = false;",
    put: "    o.cut = false;\n    this.#credit = BUDGET_TOKENS * BUDGET_REFILL_MS;\n    o.paused = false;",
    kills: [/^T15 visibility or a click as the first call after the stop slept/],
    oracle: true,
  },
  {
    name: "view-never-says-the-budget-is-limiting",
    breaks: "the view says when the budget is what holds the next round",
    find: "      limiting = this.#offered(this.#earliest(now, this.#want.hint, this.#want.click, false)) !== eligibleAt;",
    put: "      limiting = false;",
    kills: [/^budget: the view says when the budget is what holds the next round/],
    oracle: true,
  },
  // ---- a cause heard after the loss (review of S6, P1) ----
  {
    name: "late-refusal-ignored",
    breaks: "a refusal heard after the loss puts the outage on the slow tier",
    find: '    if (cause === "refused" || cause === "incompatible") o.slow = true;\n    return true;\n  }\n\n  /** Leave',
    put: "    return true;\n  }\n\n  /** Leave",
    kills: [/^a cause heard after the loss/],
    oracle: true,
  },
  {
    name: "late-busy-ignored",
    breaks: "a busy heard after the loss holds the next round 5 s from that reply",
    find: '    this.#unexplained = null;\n    if (cause === "busy") this.#hold(now);\n',
    put: "    this.#unexplained = null;\n",
    kills: [/^a cause heard after the loss/],
    oracle: true,
  },
  {
    name: "cause-of-any-loss",
    breaks: "a cause is taken for the connection that was lost without one, and no other",
    find: "    if (o === null || this.#unexplained !== round) return false;",
    put: "    if (o === null) return false;",
    kills: [/^a cause heard after the loss/, /^handoff: A ends and nobody says why/],
    oracle: true,
  },
  {
    name: "cause-taken-twice",
    breaks: "a loss has one cause",
    find: '    this.#unexplained = null;\n    if (cause === "busy") this.#hold(now);\n',
    put: '    if (cause === "busy") this.#hold(now);\n',
    kills: [/^a cause heard after the loss/],
    oracle: true,
  },
  {
    name: "cause-after-the-replacement",
    breaks: "once another connection is installed the old one's cause changes nothing",
    find: "    this.#want = { hint: false, click: false };\n    this.#unexplained = null;\n",
    put: "    this.#want = { hint: false, click: false };\n",
    kills: [/^a cause heard after the loss/],
    oracle: true,
  },
  // ---- clock readings (review P2) ----
  {
    name: "numeric-string-accepted-as-a-clock",
    breaks: "a clock reading that is not a number is ignored",
    find: '    const read = typeof raw === "number" ? Math.floor(raw) : NaN;',
    put: "    const read = Math.floor(Number(raw));",
    kills: [/^P1 a clock reading that is not a number, or is beyond CLOCK_MAX_MS/],
    oracle: true,
  },
  {
    name: "clock-beyond-the-exact-range-accepted",
    breaks: "a clock reading above CLOCK_MAX_MS is ignored: 2**66 cannot start round after round at one instant",
    find: "    const now = read > this.#now && read <= CLOCK_MAX_MS ? read : this.#now;",
    put: "    const now = read > this.#now && Number.isFinite(read) ? read : this.#now;",
    kills: [/^P1 a clock reading that is not a number, or is beyond CLOCK_MAX_MS/],
    oracle: true,
  },
];

const work = mkdtempSync(join(tmpdir(), "pacing-mutants-"));
process.on("exit", () => rmSync(work, { recursive: true, force: true }));

let running = 0;
const waiting = [];
const slot = () => (running < 6 ? (running++, Promise.resolve()) : new Promise((go) => waiting.push(go)));
const release = () => {
  const next = waiting.shift();
  if (next) next();
  else running--;
};

/** Run both test files against `text` as pacing.ts. Resolves with the exit code and the tests by outcome. */
async function run(name, text) {
  await slot();
  try {
    const dir = join(work, name);
    mkdirSync(dir);
    for (const f of [...TESTS, "relay-config.ts"]) copyFileSync(join(here, f), join(dir, f));
    writeFileSync(join(dir, "pacing.ts"), text);
    const env = { ...process.env, RANDOM_SEEDS: "60", RANDOM_STEPS: "1500" };
    delete env.NODE_TEST_CONTEXT; // or the child would report to a parent runner that is not there
    delete env.RANDOM_SEED;
    const child = spawn(process.execPath, ["--test", "--test-reporter=tap", ...TESTS], { cwd: dir, env, stdio: ["ignore", "pipe", "pipe"] });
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
  return n === 1 ? source.replace(m.find, () => m.put) : new Error(`${m.name}: the text to change occurs ${n} times in pacing.ts, not once`);
}

// Everything is started now and runs six at a time; each test below awaits its own.
const control = run("control", source);
const runs = new Map(MUTANTS.map((m) => [m.name, (async () => {
  const text = mutate(m);
  return text instanceof Error ? text : run(m.name, text);
})()]));

test("control: the unchanged module passes both files in the copy", async () => {
  const r = await control;
  assert.equal(r.code, 0, r.out.slice(-2000));
  assert.deepEqual(r.failed, []);
  assert.ok(r.passed.length >= 75, `${r.passed.length} tests ran`);
  assert.equal(new Set(MUTANTS.map((m) => m.name)).size, MUTANTS.length, "mutant names are distinct");
  console.log(`# pacing mutants: control passed ${r.passed.length} tests; ${MUTANTS.length} mutants`);
});

for (const m of MUTANTS) {
  test(`mutant ${m.name}: ${m.breaks}`, async () => {
    const r = await runs.get(m.name);
    if (r instanceof Error) throw r;
    assert.notEqual(r.code, 0, "the mutant passed every test");
    for (const k of m.kills) assert.ok(r.failed.some((f) => k.test(f)), `not failed: ${k}; failed were ${JSON.stringify(r.failed)}`);
    if (m.shows) assert.match(r.out, m.shows);
    const oracle = r.failed.some((f) => ORACLE.test(f));
    const adversary = r.failed.some((f) => ADVERSARY.test(f));
    console.log(`# mutant ${m.name}: ${r.failed.length} tests fail (${r.failed.filter((f) => !ORACLE.test(f) && !ADVERSARY.test(f)).length} named, oracle ${oracle ? "yes" : "no"}, adversaries ${adversary ? "yes" : "no"})`);
    assert.equal(oracle, m.oracle, `the randomized oracle ${oracle ? "noticed" : "did not notice"}`);
    assert.equal(adversary, m.adversary === true, `the adversary test ${adversary ? "failed" : "passed"}`);
  });
}
