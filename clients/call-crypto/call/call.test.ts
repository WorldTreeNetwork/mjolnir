// SPDX-License-Identifier: AGPL-3.0-or-later
// C3 phase 1 acceptance (amendment-2026-12-06-h264-c3.md §1, §3, §5). Transport-free; node --test and bun.
// Fixed test sentinels only — no real tokens or keys.
import { test } from "node:test";
import assert from "node:assert/strict";
import { webcrypto } from "node:crypto";
import { b58encode } from "./b58.ts";
import { INVITE_MAX, b64urlEncode, composeInvite, parseInvite } from "./invite.ts";
import { parseOwnerMint } from "./owner-token.ts";
import { OwnerInvites } from "./owner-invites.ts";
import { admitInvite, contextFor, importSecret, sameCallKey, startOwnerCall, type KeyProbe, type Subtle } from "./credential.ts";
import { Admission } from "./admission.ts";
import { admissionUrl, parseRelays, redact } from "./relay-config.ts";
import { OUTGOING_GAP_MS, OUTGOING_STALLED_MS, Outgoing, STARTUP_BOUND_MS, AudioAvailability, DeviceCounts, VideoAvailability, captureFailure, devicePhase, summarize, type AudioCode, type DevicePhase, type Timers, type VideoCode } from "./media-state.ts";
import { CALL_VIDEO_CODEC, capabilities, classifyH264, type HangProbe } from "./codec-policy.ts";
import { bootstrap, type BootWindow } from "./bootstrap.ts";

const subtle = webcrypto.subtle as unknown as Subtle;
const OWNER = b58encode(new Uint8Array(32).fill(7));
const ROOT = `t/${OWNER}/room1`;
const KEY = new Uint8Array(32).map((_, i) => i + 1);
const K = b64urlEncode(KEY);
const TOKEN = "hdrSENTINEL.C3TOKENSENTINEL.sigSENTINEL";
const valid = () => `v=1&p=moq-e2ee-01-wip&kid=1&k=${K}&t=${TOKEN}&root=${ROOT}&label=guest1&exp=4000000000`;
const removed = (labels: unknown) => b64urlEncode(new TextEncoder().encode(JSON.stringify(labels)));
const CODES = new Set(["invite_invalid", "invite_unsupported", "invite_import_failed"]);

// ---------- §5 invite parser ----------
test("§5: a valid invite parses; owner and room come from the canonical root", () => {
  const r = parseInvite(valid());
  assert.ok(r.ok);
  assert.deepEqual([r.invite.owner, r.invite.room, r.invite.label, r.invite.kid, r.invite.exp], [OWNER, "room1", "guest1", 1, 4000000000]);
  assert.deepEqual([...r.invite.key], [...KEY]);
  assert.deepEqual(r.invite.removedLabels, []);
});

const malformed: [string, string, string?][] = [
  ["unknown field", valid() + "&x=1"],
  ["duplicate field", valid() + "&label=guest2"],
  ["missing token", valid().replace(`&t=${TOKEN}`, "")],
  ["missing exp", valid().replace("&exp=4000000000", "")],
  ["empty part", valid() + "&"],
  ["bare name", valid() + "&kid"],
  ["unsupported version", valid().replace("v=1", "v=2"), "invite_unsupported"],
  ["unsupported profile", valid().replace("moq-e2ee-01-wip", "moq-e2ee-01"), "invite_unsupported"],
  ["kid leading zero", valid().replace("kid=1", "kid=01")],
  ["kid beyond u53", valid().replace("kid=1", "kid=9007199254740993")],
  ["key 42 chars", valid().replace(K, K.slice(1))],
  ["key 44 chars", valid().replace(K, K + "A")],
  ["key noncanonical tail bits", valid().replace(K, K.slice(0, 42) + (K[42] === "B" ? "C" : "B"))],
  ["key percent-encoded", valid().replace(K, "%41" + K.slice(3))],
  ["token whitespace", valid().replace(TOKEN, "a.b c.d")],
  ["token not jwt-shaped", valid().replace(TOKEN, "abc")],
  ["open root", valid().replace(ROOT, `t/${OWNER}/~open/room1`)],
  ["owner not 32 bytes", valid().replace(ROOT, `t/${b58encode(new Uint8Array(31).fill(7))}/room1`)],
  ["root encoded slash", valid().replace(ROOT, `t%2F${OWNER}/room1`)],
  ["label too long", valid().replace("label=guest1", `label=${"a".repeat(65)}`)],
  ["label dot", valid().replace("label=guest1", "label=..")],
  ["exp zero", valid().replace("exp=4000000000", "exp=0")],
  ["oversize", valid() + "&removedLabels=" + "A".repeat(INVITE_MAX)],
  ["removedLabels duplicate", valid() + `&removedLabels=${removed(["a", "a"])}`],
  ["removedLabels 33 entries", valid() + `&removedLabels=${removed(Array.from({ length: 33 }, (_, i) => `l${i}`))}`],
  ["removedLabels noncanonical label", valid() + `&removedLabels=${removed(["a/b"])}`],
  ["removedLabels not array", valid() + `&removedLabels=${removed({ a: 1 })}`],
  ["removedLabels over 4096 chars", valid() + `&removedLabels=${"A".repeat(4100)}`],
];
for (const [name, frag, code = "invite_invalid"] of malformed)
  test(`§5: malformed invite refused, not truncated: ${name}`, () => {
    const r = parseInvite(frag);
    assert.equal(r.ok, false);
    assert.equal((r as { error: string }).error, code);
  });

test("§5: removedLabels within bounds parses (32 unique canonical labels)", () => {
  const labels = Array.from({ length: 32 }, (_, i) => `l${i}`);
  const r = parseInvite(valid() + `&removedLabels=${removed(labels)}`);
  assert.ok(r.ok);
  assert.deepEqual(r.invite.removedLabels, labels);
});

test("§3: a composed invite round-trips through the §5 parser", () => {
  const frag = composeInvite({ kid: 3, key: KEY, removedLabels: ["gone"], token: TOKEN, root: ROOT, label: "guest9", exp: 4000000001 });
  const r = parseInvite(frag);
  assert.ok(r.ok);
  assert.deepEqual([r.invite.kid, r.invite.label, r.invite.removedLabels, [...r.invite.key]], [3, "guest9", ["gone"], [...KEY]]);
});

// ---------- §5 key import, zeroing, secret-free errors ----------
function spySubtle(fail = false) {
  const seen: Uint8Array[] = [];
  const s: Subtle = {
    async importKey(f, key, alg, ext, use) {
      seen.push(key);
      assert.equal(key.some((b) => b !== 0), true, "bytes are intact while importing");
      if (fail) throw new Error("import refused " + Array.from(key).join(","));
      return subtle.importKey(f, Uint8Array.from(key), alg, ext, use);
    },
  };
  return { s, seen };
}

test("§5: temporary key bytes are zero after a successful import, and the handle is non-extractable", async () => {
  const { s, seen } = spySubtle();
  const r = await admitInvite(valid(), s);
  assert.ok(r.ok);
  assert.equal(seen.length, 1);
  assert.ok(seen[0].every((b) => b === 0));
  assert.equal(r.credential.secret.extractable, false);
  await assert.rejects(webcrypto.subtle.exportKey("raw", r.credential.secret as any));
});

test("§5: temporary key bytes are zero after a failed import, and the error carries no input", async () => {
  const { s, seen } = spySubtle(true);
  const r = await admitInvite(valid(), s);
  assert.equal(r.ok, false);
  assert.ok(seen[0].every((b) => b === 0));
  assert.ok(CODES.has((r as { error: string }).error));
});

test("§5: every error code is a fixed secret-free string (no key, token or root bytes)", async () => {
  for (const [, frag] of malformed) {
    const r = await admitInvite(frag, subtle);
    assert.equal(r.ok, false);
    const e = (r as { error: string }).error;
    assert.ok(CODES.has(e), e);
    for (const secret of [K, TOKEN, OWNER, "SENTINEL"]) assert.ok(!e.includes(secret));
  }
});

// ---------- §3 owner mint paste ----------
const mintJson = (over: Record<string, unknown> = {}) =>
  JSON.stringify({ token: TOKEN, expires: 4000000000, root: ROOT, publish: "guest1/**", subscribe: "**", relay_host: "evil.example:443", kind: "protected", ...over });

test("§3: the actual mint response shape is accepted; extra fields are ignored and relay_host is not a destination", () => {
  const r = parseOwnerMint(mintJson(), { nowSec: 1000 });
  assert.ok(r.ok);
  assert.deepEqual(r.mint, { token: TOKEN, expires: 4000000000, root: ROOT, owner: OWNER, room: "room1", label: "guest1" });
  assert.ok(!JSON.stringify(r.mint).includes("evil.example"));
});

test("§3: omitted kind means protected (mint default)", () => {
  const { kind, ...rest } = JSON.parse(mintJson());
  assert.ok(parseOwnerMint(JSON.stringify(rest), { nowSec: 1000 }).ok);
  void kind;
});

test("§3: the JWT is never decoded: claims inside the token cannot change routing", () => {
  const forged = `${b64urlEncode(new TextEncoder().encode('{"alg":"none"}'))}.${b64urlEncode(new TextEncoder().encode(`{"root":"t/${OWNER}/other","publish":["admin/**"]}`))}.sig`;
  const r = parseOwnerMint(mintJson({ token: forged }), { nowSec: 1000 });
  assert.ok(r.ok);
  assert.deepEqual([r.mint.root, r.mint.label], [ROOT, "guest1"]);
});

for (const [name, over, expect, code] of [
  ["open kind", { kind: "open" }, {}, "mint_paste_kind"],
  ["open root", { root: `t/${OWNER}/~open/room1`, kind: undefined }, {}, "mint_paste_kind"],
  ["wrong root shape", { root: "t/x/room1" }, {}, "mint_paste_root"],
  ["label mismatch", {}, { label: "guest2" }, "mint_paste_label"],
  ["publish not label/**", { publish: "**" }, {}, "mint_paste_label"],
  ["publish array (claims schema, not response)", { publish: ["guest1/**"] }, {}, "mint_paste_label"],
  ["missing expires", { expires: undefined }, {}, "mint_paste_invalid"],
  ["token with whitespace", { token: "a.b c.d" }, {}, "mint_paste_invalid"],
  ["expired", { expires: 999 }, {}, "mint_paste_expired"],
  ["different call root", { root: `t/${OWNER}/room2` }, { root: ROOT }, "mint_paste_root_mismatch"],
] as const)
  test(`§3: owner paste refused: ${name}`, () => {
    const r = parseOwnerMint(mintJson(over as Record<string, unknown>), { nowSec: 1000, ...(expect as object) });
    assert.equal(r.ok, false);
    assert.equal((r as { error: string }).error, code);
  });

test("§3: non-JSON paste is refused with a code that does not echo it", () => {
  const r = parseOwnerMint(`not json ${TOKEN}`, { nowSec: 1 });
  assert.equal(r.ok, false);
  assert.ok(!(r as { error: string }).error.includes("SENTINEL"));
});

// ---------- §3 owner call custody ----------
test("§3: each start-call makes a fresh secret; the invite carries it; discard zeroes it and blocks reuse", async () => {
  const buffers: Uint8Array[] = [];
  let n = 0;
  const random = (b: Uint8Array<ArrayBuffer>) => {
    b.fill(++n);
    buffers.push(b);
    return b;
  };
  const a = startOwnerCall(subtle, random);
  const b = startOwnerCall(subtle, random);
  const mint = (parseOwnerMint(mintJson(), { nowSec: 1 }) as any).mint;
  const ka = (parseInvite(a.invite(mint)) as any).invite.key;
  const kb = (parseInvite(b.invite(mint)) as any).invite.key;
  assert.notDeepEqual([...ka], [...kb]);
  const h = await a.handle();
  assert.equal(h.extractable, false);
  a.discard();
  assert.ok(a.discarded && buffers[0].every((x) => x === 0));
  assert.throws(() => a.invite(mint), /call_discarded/);
  await assert.rejects(a.handle(), /call_discarded/);
});

test("§3: context is label-bound per D1", () => {
  assert.equal(contextFor(OWNER, "room1", "guest1"), `mjolnir-call/v1/${OWNER}/room1/guest1`);
});

// ---------- §3 refresh vs rekey; fixed guest deadline ----------
test("§3: a refreshed token never moves the guest deadline; it is used for the next admission only", () => {
  const g = new Admission("guest", { token: "a.b.c", exp: 2000, root: ROOT, label: "guest1" });
  assert.deepEqual(g.refresh({ token: "d.e.f", exp: 9000, root: ROOT, label: "guest1" }, 1000, true), { ok: true });
  assert.equal(g.token, "d.e.f");
  assert.equal(g.deadline, 2000);
  assert.equal(g.ended(2000), true);
});

test("§3: refresh is not rekey: a different credential, call or label is refused", () => {
  const g = new Admission("guest", { token: "a.b.c", exp: 2000, root: ROOT, label: "guest1" });
  assert.deepEqual(g.refresh({ token: "x.y.z", exp: 3000, root: ROOT, label: "guest1" }, 1000, false), { ok: false, error: "refresh_wrong_key" });
  assert.deepEqual(g.refresh({ token: "x.y.z", exp: 3000, root: `t/${OWNER}/room2`, label: "guest1" }, 1000, true), { ok: false, error: "refresh_wrong_call" });
  assert.deepEqual(g.refresh({ token: "x.y.z", exp: 3000, root: ROOT, label: "guest2" }, 1000, true), { ok: false, error: "refresh_wrong_label" });
  assert.equal(g.token, "a.b.c");
});

test("§3 (R7): a SHORTER guest replacement never moves the fixed deadline; its expiry only constrains admission", () => {
  const g = new Admission("guest", { token: "a.b.c", exp: 2000, root: ROOT, label: "guest1" });
  assert.deepEqual(g.refresh({ token: "d.e.f", exp: 1500, root: ROOT, label: "guest1" }, 1000, true), { ok: true });
  assert.equal(g.deadline, 2000, "the countdown stays at the first admitted exp");
  assert.equal(g.secondsLeft(1000), 1000);
  assert.equal(g.token, "d.e.f");
  assert.equal(g.tokenExp, 1500);
  assert.equal(g.admissible(1499), true);
  assert.equal(g.admissible(1500), false, "the replacement token cannot admit past its own exp");
  assert.equal(g.ended(1500), false, "the call itself has not ended");
});

test("§3: the owner's own refresh extends the owner session (owner can mint)", () => {
  const o = new Admission("owner", { token: "a.b.c", exp: 2000, root: ROOT, label: "host" });
  o.refresh({ token: "d.e.f", exp: 5000, root: ROOT, label: "host" }, 1000, true);
  assert.equal(o.deadline, 5000);
});

// ---------- §3 relays and redaction ----------
test("§3: relays come only from the trusted list, as explicit https host:port", () => {
  assert.deepEqual(parseRelays("https://relay.example:443 https://b.example:4443/"), { ok: true, relays: ["https://relay.example:443", "https://b.example:4443"] });
  for (const bad of ["", "http://r.example:443", "https://r.example", "wss://r.example:443", "https://r.example:443/path", "https://r.example:443/?x=1", "https://u:p@r.example:443", "https://r.example:0", "https://a:1 https://b:2 https://c:3 https://d:4 https://e:5"])
    assert.equal(parseRelays(bad).ok, false, bad);
});

test("§3: the admission URL is the selected relay plus jwt only; redaction removes it", () => {
  const href = admissionUrl("https://relay.example:443", TOKEN);
  assert.equal(href, `https://relay.example:443/?jwt=${TOKEN}`);
  const msg = redact(`WebTransport failed for ${href} eyJhbGc.eyJzdWIi.sig#v=1&k=${K}`);
  for (const s of [TOKEN, K, "SENTINEL", "eyJzdWIi"]) assert.ok(!msg.includes(s), msg);
});

// ---------- §1 codec policy and media states ----------
test("§1: the call video codec is the avc1 prefix (camera, screen, renditions share it)", () => {
  assert.equal(CALL_VIDEO_CODEC, "avc1");
});

function probe(answer: (c: HangProbe) => unknown) {
  const configs: HangProbe[] = [];
  return { configs, fn: async (c: HangProbe) => { configs.push(c); const a = answer(c); if (a instanceof Error) throw a; return a as { supported?: boolean }; } };
}
/** The exact config shape Hang 4a6f522 #bestCodec probes (bitrate = its ceiling, constant mode). */
const hangProbe = (codec: string, hardwareAcceleration: "prefer-hardware" | "prefer-software") => ({
  codec,
  width: 640,
  height: 480,
  framerate: 30,
  bitrate: 1_456_000,
  bitrateMode: "constant" as const,
  latencyMode: "realtime" as const,
  hardwareAcceleration,
  avc: { format: "annexb" as const },
});
const SOFTWARE = ["avc1.640028", "avc1.4D401F", "avc1.42E01E"].map((c) => hangProbe(c, "prefer-software"));
const HARDWARE = ["avc1.640028", "avc1.4D401F", "avc1.42E01E"].map((c) => hangProbe(c, "prefer-hardware"));

test("§1 R5: every exact Hang probe answering supported:false → unsupported; exactly those configs are asked", async () => {
  const p = probe(() => ({ supported: false }));
  assert.equal(await classifyH264(p.fn, [...HARDWARE, ...SOFTWARE]), "unsupported");
  assert.deepEqual(p.configs, [...HARDWARE, ...SOFTWARE]);
  assert.equal(await classifyH264(probe(() => ({ supported: false })).fn, SOFTWARE), "unsupported", "Safari/old Firefox: software pass only");
});

test("§1 R5: weaker probes (no bitrate / bitrate mode) or an incomplete candidate set are inconclusive, never unsupported", async () => {
  const no = () => ({ supported: false });
  const weak = SOFTWARE.map(({ bitrate: _b, bitrateMode: _m, ...rest }) => rest);
  assert.equal(await classifyH264(probe(no).fn, weak as never), "inconclusive");
  assert.equal(await classifyH264(probe(no).fn, SOFTWARE.slice(1)), "inconclusive", "a software candidate missing");
  assert.equal(await classifyH264(probe(no).fn, [{ ...SOFTWARE[0], bitrateMode: "variable" as never }, ...SOFTWARE.slice(1)]), "inconclusive");
  assert.equal(await classifyH264(probe(no).fn, [{ ...SOFTWARE[0], codec: "vp09.00.10.08" }, ...SOFTWARE.slice(1)]), "inconclusive", "non-avc1 never probed");
  assert.equal(await classifyH264(probe(no).fn, undefined), "inconclusive", "the page cannot derive Hang's coded size");
});

test("§1: a throw, a missing answer or a missing API is inconclusive, never unsupported", async () => {
  assert.equal(await classifyH264(probe(() => new Error("x")).fn, SOFTWARE), "inconclusive");
  assert.equal(await classifyH264(probe(() => ({})).fn, SOFTWARE), "inconclusive");
  assert.equal(await classifyH264(undefined, SOFTWARE), "inconclusive");
  assert.equal(await classifyH264(probe((c) => ({ supported: c.codec === "avc1.42E01E" })).fn, SOFTWARE), "supported");
});

function fakeTimers() {
  let id = 0;
  const pending = new Map<number, { fn: () => void; at: number }>();
  let now = 0;
  const t: Timers & { advance(ms: number): void; pending: Map<number, unknown> } = {
    set(fn, ms) {
      pending.set(++id, { fn, at: now + ms });
      return id;
    },
    clear(h) {
      pending.delete(h as number);
    },
    advance(ms) {
      now += ms;
      for (const [k, v] of [...pending]) if (v.at <= now) {
        pending.delete(k);
        v.fn();
      }
    },
    pending,
  };
  return t;
}

test("§1: no output → only video_unavailable/startup_timeout at 10 s, never codec_unsupported", () => {
  const t = fakeTimers();
  const v = new VideoAvailability(t);
  const a = v.newAttempt();
  v.conditions(a, { enabled: true, demand: true, captureReady: true });
  t.advance(STARTUP_BOUND_MS - 1);
  assert.equal(v.state.code, "video_starting");
  t.advance(1);
  assert.deepEqual([v.state.code, v.state.reason], ["video_unavailable", "startup_timeout"]);
});

test("§1: the bound starts only with capture ready + enabled + demand", () => {
  const t = fakeTimers();
  const v = new VideoAvailability(t);
  const a = v.newAttempt();
  v.conditions(a, { enabled: true, captureReady: true });
  v.conditions(a, { demand: false });
  t.advance(60_000);
  assert.equal(t.pending.size, 0);
  assert.notEqual(v.state.code, "video_unavailable");
  v.conditions(a, { enabled: false, demand: true });
  t.advance(60_000);
  assert.equal(v.state.code, "video_disabled");
});

test("§1: a manifest refresh (same conditions again) does not restart the bound", () => {
  const t = fakeTimers();
  const v = new VideoAvailability(t);
  const a = v.newAttempt();
  v.conditions(a, { enabled: true, demand: true, captureReady: true });
  t.advance(6000);
  v.conditions(a, { enabled: true, demand: true, captureReady: true });
  t.advance(4000);
  assert.equal(v.state.reason, "startup_timeout");
});

test("§1: slow success inside and after 10 s (same attempt) both recover to live", () => {
  for (const at of [9000, 15000]) {
    const t = fakeTimers();
    const v = new VideoAvailability(t);
    const a = v.newAttempt();
    v.conditions(a, { enabled: true, demand: true, captureReady: true });
    t.advance(at);
    v.emitted(a, "avc1.42E01E");
    assert.deepEqual([v.state.code, v.state.codec], ["video_live", "avc1.42E01E"]);
  }
});

test("§1: a late success from a replaced attempt is ignored; mute/replace/leave cancel the bound", () => {
  for (const why of ["mute", "replace", "leave"] as const) {
    const t = fakeTimers();
    const v = new VideoAvailability(t);
    const a = v.newAttempt();
    v.conditions(a, { enabled: true, demand: true, captureReady: true });
    v.fence(why);
    assert.equal(t.pending.size, 0, why);
    v.emitted(a, "avc1.42E01E");
    v.failed(a, "codec_unsupported");
    t.advance(20_000);
    assert.notEqual(v.state.code, "video_live", why);
    assert.notEqual(v.state.code, "video_codec_unsupported", why);
    assert.notEqual(v.state.code, "video_unavailable", why);
  }
});

test("§1: a non-avc1 emitted catalog is never live (no silent VP9)", () => {
  const v = new VideoAvailability(fakeTimers());
  const a = v.newAttempt();
  v.conditions(a, { enabled: true, demand: true, captureReady: true });
  v.emitted(a, "vp09.00.10.08");
  assert.deepEqual([v.state.code, v.state.reason], ["video_encoder_error", "non_avc1_catalog"]);
});

test("§1: explicit failures map to distinct codes; disable after live clears live", () => {
  const map = { api_missing: "video_api_missing", permission_denied: "video_permission_denied", no_device: "video_no_device", encoder_error: "video_encoder_error", codec_unsupported: "video_codec_unsupported", unknown: "video_unavailable" } as const;
  for (const [f, code] of Object.entries(map)) {
    const v = new VideoAvailability(fakeTimers());
    const a = v.newAttempt();
    v.failed(a, f as keyof typeof map);
    assert.equal(v.state.code, code);
  }
  const v = new VideoAvailability(fakeTimers());
  const a = v.newAttempt();
  v.conditions(a, { enabled: true, demand: true, captureReady: true });
  v.emitted(a, "avc1.640028");
  v.conditions(a, { enabled: false });
  assert.equal(v.state.code, "video_disabled");
});

test("§1: camera NotAllowedError → video_permission_denied while audio stays live (partial)", () => {
  const v = new VideoAvailability(fakeTimers());
  const au = new AudioAvailability();
  const va = v.newAttempt();
  const aa = au.newAttempt();
  au.live(aa);
  v.failed(va, captureFailure({ name: "NotAllowedError" }) as "permission_denied");
  assert.equal(v.state.code, "video_permission_denied");
  assert.equal(au.state.code, "audio_live");
  assert.deepEqual(summarize(v.state.code, au.state.code, "data_live"), { video: "video_permission_denied", audio: "audio_live", data: "data_live", partial: true });
});

test("§1/§4 (R4): AudioEncoder, AudioDecoder and AudioWorklet each gate BOTH audio paths; video independent", () => {
  const fn = () => {};
  const all = { isSecureContext: true, VideoEncoder: fn, VideoDecoder: fn, AudioEncoder: fn, AudioDecoder: fn, AudioWorkletNode: fn, WebTransport: fn, getUserMedia: fn, getDisplayMedia: fn };
  assert.deepEqual([capabilities(all).audioPublish, capabilities(all).audioWatch], [true, true]);
  for (const missing of ["AudioEncoder", "AudioDecoder", "AudioWorkletNode"] as const) {
    const c = capabilities({ ...all, [missing]: undefined });
    assert.deepEqual([c.audioPublish, c.audioWatch, c.videoPublish, c.videoWatch, c.screen], [false, false, true, true, true], missing);
  }
  // Watching audio needs no microphone; publishing does.
  const noMic = capabilities({ ...all, getUserMedia: undefined });
  assert.deepEqual([noMic.audioPublish, noMic.audioWatch], [false, true]);
  const au = new AudioAvailability();
  au.failed(au.newAttempt(), "api_missing");
  assert.equal(au.state.code, "audio_api_missing");
  assert.ok(Object.values(capabilities({ ...all, isSecureContext: false })).every((x) => x === false));
});

// ---------- §5 bootstrap ordering ----------
function fakeWindow(initialHash: string, opts: { scrub?: "ok" | "throw" | "noop" } = {}) {
  const order: string[] = [];
  let hash = initialHash;
  let pathname = "/call/";
  let search = "";
  const win: BootWindow = {
    location: {
      get hash() {
        order.push("read-hash");
        return hash;
      },
      get search() {
        return search;
      },
      get pathname() {
        return pathname;
      },
    },
    history: {
      replaceState(_d, _u, url) {
        order.push("scrub");
        if (opts.scrub === "throw") throw new Error("SecurityError");
        if (opts.scrub === "noop") return;
        hash = "";
        search = "";
        pathname = url;
      },
    },
  };
  return { win, order };
}

const bootCases: [string, string, string][] = [
  ["valid", "#" + valid(), "guest"],
  ["empty", "", "invite_needed"],
  ["malformed", "#v=1&p=moq-e2ee-01-wip&kid=1", "invite_error"],
  ["oversize", "#" + "a".repeat(INVITE_MAX + 10), "invite_error"],
  ["duplicate", "#" + valid() + "&k=" + K, "invite_error"],
  ["unknown", "#" + valid() + "&relay=https://evil.example:443", "invite_error"],
];
for (const [name, hash, kind] of bootCases)
  test(`§5: bootstrap scrubs before parse/import/app for every load: ${name}`, async () => {
    const { win, order } = fakeWindow(hash);
    const saw: string[] = [];
    const s: Subtle = {
      async importKey(...a) {
        order.push("import");
        return subtle.importKey(...a);
      },
    };
    const origFetch = globalThis.fetch;
    globalThis.fetch = (() => {
      throw new Error("network before validation");
    }) as typeof fetch;
    try {
      const out = await bootstrap(win, {
        subtle: s,
        loadApp: (st) => {
          assert.equal(win.location.hash, "", "the URL is clean before the app loads");
          order.push("app");
          saw.push(st.kind);
        },
        scrubFailed: () => order.push("scrub-failed"),
        invalid: () => order.push("recovery"),
      });
      assert.equal(out.kind, kind);
    } finally {
      globalThis.fetch = origFetch;
    }
    assert.deepEqual(order.slice(0, 2), ["read-hash", "scrub"]);
    // R6: only a valid invite or an empty URL loads the application.
    assert.equal(order.at(-1), kind === "invite_error" ? "recovery" : "app");
    if (kind !== "guest") assert.ok(!order.includes("import"));
    assert.deepEqual(saw, kind === "invite_error" ? [] : [kind]);
  });

for (const mode of ["throw", "noop"] as const)
  test(`§5: scrub failure (${mode}) → bootstrap_scrub_failed, no import, no app, no connect`, async () => {
    const { win, order } = fakeWindow("#" + valid(), { scrub: mode });
    let app = false;
    const out = await bootstrap(win, { subtle, loadApp: () => void (app = true), scrubFailed: () => order.push("scrub-failed"), invalid: () => void (app = true) });
    assert.equal(out.kind, "bootstrap_scrub_failed");
    assert.equal(app, false);
    assert.ok(!order.includes("import"));
    assert.equal(order.at(-1), "scrub-failed");
  });

test("§5: a guest start state carries a handle, not bytes; invite_error carries only a code", async () => {
  const { win } = fakeWindow("#" + valid());
  const out = await bootstrap(win, { subtle, loadApp: () => {}, scrubFailed: () => {}, invalid: () => {} });
  assert.equal(out.kind, "guest");
  const flat = JSON.stringify(out, (_k, v) => (v instanceof Uint8Array ? "BYTES" : v));
  assert.ok(!flat.includes("BYTES") && !flat.includes(K));
  const bad = await bootstrap(fakeWindow("#v=1&k=" + K).win, { subtle, loadApp: () => {}, scrubFailed: () => {}, invalid: () => {} });
  assert.ok(!JSON.stringify(bad).includes(K));
});

// ---------- R7: actual key equality, with custody of both derivations ----------
const rawKey = (fill: number) => new Uint8Array(32).fill(fill);

test("R7: identical secrets compare equal; same kid with a different secret does not (real WebCrypto)", async () => {
  const a = await importSecret(subtle, rawKey(7));
  const b = await importSecret(subtle, rawKey(7));
  const c = await importSecret(subtle, rawKey(8));
  const ws = webcrypto.subtle as unknown as KeyProbe;
  assert.deepEqual(await sameCallKey(ws, a, b), { ok: true, same: true });
  assert.deepEqual(await sameCallKey(ws, a, c), { ok: true, same: false });
});

function spyProbe(fail: "none" | "first" | "second" | "both") {
  const outputs: Uint8Array[] = [];
  let n = 0;
  const probe: KeyProbe = {
    async deriveBits() {
      const i = n++;
      await new Promise((r) => setImmediate(r));
      if (fail === "both" || (fail === "first" && i === 0) || (fail === "second" && i === 1)) throw new Error("OperationError SECRET_SENTINEL");
      const buf = new ArrayBuffer(32);
      new Uint8Array(buf).fill(0xa5);
      outputs.push(new Uint8Array(buf));
      return buf;
    },
  };
  return { probe, outputs };
}

for (const fail of ["none", "first", "second", "both"] as const)
  test(`R7: every derivation output is zeroed (failure: ${fail}); failure is a bounded code`, async () => {
    const { probe, outputs } = spyProbe(fail);
    const k = {} as CryptoKey;
    const r = await sameCallKey(probe, k, k);
    if (fail === "none") assert.deepEqual(r, { ok: true, same: true });
    else assert.deepEqual(r, { ok: false, error: "refresh_key_check_failed" });
    assert.equal(outputs.length, fail === "none" ? 2 : fail === "both" ? 0 : 1);
    for (const o of outputs) assert.ok(o.every((x) => x === 0), "derived bytes zeroed");
    assert.ok(!JSON.stringify(r).includes("SECRET"));
  });

// ---------- R6: an invalid invite never loads the session/media application ----------
for (const [name, hash] of bootCases.filter(([, , kind]) => kind === "invite_error"))
  test(`R6: invalid invite (${name}) shows recovery without importing the app`, async () => {
    const { win } = fakeWindow(hash);
    const loaded: string[] = [];
    const recovered: string[] = [];
    const out = await bootstrap(win, {
      subtle,
      loadApp: (st) => void loaded.push(st.kind),
      scrubFailed: () => {},
      invalid: (error) => void recovered.push(error),
    });
    assert.equal(out.kind, "invite_error");
    assert.deepEqual(loaded, [], "no application import for an invalid invite");
    assert.equal(recovered.length, 1);
  });

test("R6: from recovery, a valid pasted invite or 'start a call' loads the app; another invalid paste does not", async () => {
  const { win } = fakeWindow("#v=1&k=bad");
  const loaded: string[] = [];
  let actions: Parameters<NonNullable<Parameters<typeof bootstrap>[1]["invalid"]>>[1] | undefined;
  await bootstrap(win, { subtle, loadApp: (st) => void loaded.push(st.kind), scrubFailed: () => {}, invalid: (_e, a) => void (actions = a) });
  assert.ok(actions);
  assert.equal(await actions.paste("v=1&k=still-bad"), "invite_invalid");
  assert.deepEqual(loaded, []);
  assert.equal(await actions.paste("https://call.example.test/call#" + valid()), undefined);
  assert.deepEqual(loaded, ["guest"]);
  // Actions are single-use once the app is loaded.
  await actions.startNew();
  assert.deepEqual(loaded, ["guest"]);
  const fresh = fakeWindow("#v=1&k=bad");
  const loaded2: string[] = [];
  await bootstrap(fresh.win, { subtle, loadApp: (st) => void loaded2.push(st.kind), scrubFailed: () => {}, invalid: (_e, a) => void a.startNew() });
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(loaded2, ["invite_needed"]);
});

test("R7: the comparison covers every byte (outputs differing only in the last byte are different keys)", async () => {
  let n = 0;
  const probe: KeyProbe = {
    async deriveBits() {
      const b = new Uint8Array(32).fill(1);
      if (n++ === 1) b[31] = 2;
      return b.buffer;
    },
  };
  assert.deepEqual(await sameCallKey(probe, {} as CryptoKey, {} as CryptoKey), { ok: true, same: false });
});

test("§1 R5: catalog withdrawal after live is unavailable (catalog_withdrawn) without restarting the bound; a later catalog recovers", () => {
  const t = fakeTimers();
  const v = new VideoAvailability(t);
  const a = v.newAttempt();
  v.conditions(a, { enabled: true, demand: true, captureReady: true });
  v.emitted(a, "avc1.640028");
  v.withdrawn(a);
  assert.deepEqual([v.state.code, v.state.reason], ["video_unavailable", "catalog_withdrawn"]);
  assert.equal(t.pending.size, 0, "no new bound from a withdrawal");
  v.withdrawn(a - 1); // stale: ignored
  v.emitted(a, "avc1.4D401F");
  assert.deepEqual([v.state.code, v.state.codec], ["video_live", "avc1.4D401F"]);
});

test("§1 R5: a withdrawal before any success is not a failure; capture loss cancels a running bound", () => {
  const t = fakeTimers();
  const v = new VideoAvailability(t);
  const a = v.newAttempt();
  v.conditions(a, { enabled: true, demand: true, captureReady: true });
  v.withdrawn(a);
  assert.equal(v.state.code, "video_starting");
  v.conditions(a, { captureReady: false }); // track muted: no frames to encode
  assert.equal(v.state.code, "video_idle");
  assert.equal(t.pending.size, 0);
  v.conditions(a, { captureReady: true });
  assert.equal(v.state.code, "video_starting");
  v.failed(a, "capture_ended");
  assert.deepEqual([v.state.code, v.state.reason], ["video_unavailable", "capture_ended"]);
  assert.equal(t.pending.size, 0);
});

// ---------- R8: in-call owner invitations (same private owner credential; no new mint/bearer) ----------
async function ownerInvites() {
  const owner = startOwnerCall(subtle, (b) => b.fill(9));
  const self = parseOwnerMint(mintJson({ publish: "host1/**" }), { nowSec: 1000 });
  assert.ok(self.ok);
  let n = 0;
  return { owner, invites: new OwnerInvites(owner, self.mint, () => `guest-n${++n}`) };
}

test("R8: an invite composed during the call admits the guest under the same call key; the suggested label advances", async () => {
  const { owner, invites } = await ownerInvites();
  assert.equal(invites.label, "guest-n1");
  const r = invites.compose(mintJson({ publish: "guest-n1/**" }), 1000);
  assert.ok(r.ok);
  assert.equal(r.label, "guest-n1");
  assert.equal(invites.label, "guest-n2");
  const g = await admitInvite(r.fragment, subtle);
  assert.ok(g.ok);
  assert.equal(g.credential.label, "guest-n1");
  assert.equal(g.credential.root, ROOT);
  assert.deepEqual(await sameCallKey(webcrypto.subtle as unknown as KeyProbe, g.credential.secret, await owner.handle()), { ok: true, same: true });
});

test("R8: the owner's own label, a label already invited, another room and a discarded call are refused", async () => {
  const { owner, invites } = await ownerInvites();
  const own = invites.compose(mintJson({ publish: "host1/**" }), 1000);
  assert.deepEqual(own, { ok: false, error: "mint_paste_label" });
  assert.ok(invites.compose(mintJson({ publish: "guest-a/**" }), 1000).ok);
  assert.deepEqual(invites.compose(mintJson({ publish: "guest-a/**" }), 1000), { ok: false, error: "mint_paste_label_used" }, "two people on one label would supersede each other (R2)");
  assert.deepEqual(invites.compose(mintJson({ root: `t/${OWNER}/room2`, publish: "guest-b/**" }), 1000), { ok: false, error: "mint_paste_root_mismatch" });
  owner.discard();
  assert.deepEqual(invites.compose(mintJson({ publish: "guest-c/**" }), 1000), { ok: false, error: "invite_unavailable" });
});

// ---------- mjolnir-hqdn.5: what the page may say about a device, from four facts ----------
// The whole table: both choices, 0 to 2 outstanding requests, 0 to 2 held tracks, every code.

const DEVICE_CODES: (VideoCode | AudioCode)[] = [
  "video_idle", "video_starting", "video_live", "video_disabled", "video_api_missing", "video_permission_denied", "video_no_device", "video_codec_unsupported", "video_encoder_error", "video_unavailable",
  "audio_idle", "audio_live", "audio_disabled", "audio_api_missing", "audio_permission_denied", "audio_no_device", "audio_unavailable",
];
const ANNOUNCED = ["video_live", "audio_live"];
const NOT_A_FAILURE = ["video_idle", "video_starting", "video_disabled", "audio_idle", "audio_disabled"];
function everyDeviceFact(fn: (f: { want: boolean; requests: number; held: number; code: VideoCode | AudioCode }, phase: DevicePhase) => void) {
  let rows = 0;
  for (const want of [true, false]) for (const requests of [0, 1, 2]) for (const held of [0, 1, 2]) for (const code of DEVICE_CODES) {
    const f = { want, requests, held, code };
    fn(f, devicePhase(f));
    rows += 1;
  }
  assert.equal(rows, 2 * 3 * 3 * 17);
}

test("mjolnir-hqdn.5: a device is off only when the choice is off, nothing is asked for and nothing is held", () => {
  everyDeviceFact((f, phase) => {
    const reallyOff = !f.want && f.requests === 0 && f.held === 0 && !ANNOUNCED.includes(f.code);
    assert.equal(phase === "off", reallyOff, JSON.stringify(f));
  });
  // The rows the review saw as "off": acquired or being acquired, the code still idle.
  assert.equal(devicePhase({ want: true, requests: 1, held: 0, code: "audio_idle" }), "starting");
  assert.equal(devicePhase({ want: true, requests: 0, held: 1, code: "audio_idle" }), "starting");
  assert.equal(devicePhase({ want: true, requests: 1, held: 0, code: "video_idle" }), "starting");
  assert.equal(devicePhase({ want: true, requests: 0, held: 1, code: "video_starting" }), "starting");
});

test("mjolnir-hqdn.5: a device is live only when the choice is on and it is announced", () => {
  everyDeviceFact((f, phase) => assert.equal(phase === "live", f.want && ANNOUNCED.includes(f.code), JSON.stringify(f)));
});

test("mjolnir-hqdn.5: switched off with a request outstanding or a track held is switching off, never off and never on", () => {
  everyDeviceFact((f, phase) => {
    if (f.want) return assert.ok(phase !== "off" && phase !== "stopping", JSON.stringify(f));
    const stillThere = f.requests > 0 || f.held > 0 || ANNOUNCED.includes(f.code);
    assert.equal(phase, stillThere ? "stopping" : "off", JSON.stringify(f));
  });
  assert.equal(devicePhase({ want: false, requests: 1, held: 0, code: "video_disabled" }), "stopping");
  assert.equal(devicePhase({ want: false, requests: 0, held: 1, code: "audio_disabled" }), "stopping");
  assert.equal(devicePhase({ want: false, requests: 0, held: 0, code: "audio_disabled" }), "off");
  // An earlier failure does not keep a device that was then switched off from reading off.
  assert.equal(devicePhase({ want: false, requests: 0, held: 0, code: "video_permission_denied" }), "off");
});

test("mjolnir-hqdn.5: switched on and not announced is waiting, starting or failed, by what is asked for, held and reported", () => {
  everyDeviceFact((f, phase) => {
    if (!f.want || ANNOUNCED.includes(f.code)) return;
    const busy = f.requests > 0 || f.held > 0;
    const expected = !NOT_A_FAILURE.includes(f.code) ? "failed" : busy ? "starting" : "waiting";
    assert.equal(phase, expected, JSON.stringify(f));
  });
  // Before there is a publisher: on, nothing asked of the browser. Not off, and not starting.
  assert.equal(devicePhase({ want: true, requests: 0, held: 0, code: "audio_idle" }), "waiting");
  assert.equal(devicePhase({ want: true, requests: 0, held: 0, code: "video_idle" }), "waiting");
  // A failure is shown as the failure whether or not the track is still held.
  assert.equal(devicePhase({ want: true, requests: 0, held: 1, code: "video_encoder_error" }), "failed");
  assert.equal(devicePhase({ want: true, requests: 0, held: 0, code: "audio_permission_denied" }), "failed");
  // Whatever else is asked for meanwhile, a reported failure is shown as the failure.
  assert.equal(devicePhase({ want: true, requests: 1, held: 0, code: "video_unavailable" }), "failed");
});

// ---------- mjolnir-hqdn.9: requests and held tracks are counted for the page ----------
// Review of repair 3, P0: a session joined in the same tab after Leave said "off" while the first
// session's requests were outstanding. The counts are an object of the page, shared by its sessions.

const DEVICE_KINDS = ["camera", "microphone", "screen"] as const;
const counts = (c: DeviceCounts) => DEVICE_KINDS.map((k) => `${c.of(k).requests}/${c.of(k).held}`).join(" ");

test("mjolnir-hqdn.9: each request, answer and stop changes one count of one device, by one", () => {
  const c = new DeviceCounts();
  assert.equal(counts(c), "0/0 0/0 0/0");
  c.asked("camera");
  c.asked("camera");
  c.asked("microphone");
  c.asked("screen");
  assert.equal(counts(c), "2/0 1/0 1/0");
  // Granted: no longer a request and a held track, in one change.
  c.answered("camera", true);
  assert.equal(counts(c), "1/1 1/0 1/0");
  // Refused: no longer a request, and nothing held.
  c.answered("microphone", false);
  assert.equal(counts(c), "1/1 0/0 1/0");
  c.answered("camera", true);
  c.answered("screen", true);
  assert.equal(counts(c), "0/2 0/0 0/1");
  // Two tracks of one device held at once (a late grant beside its replacement): stopping one
  // leaves the other counted (review of repair 3, P2, mjolnir-hqdn.8).
  c.released("camera");
  assert.equal(counts(c), "0/1 0/0 0/1");
  c.released("camera");
  c.released("screen");
  assert.equal(counts(c), "0/0 0/0 0/0");
  // A copy: nobody outside can change a count.
  c.of("camera").requests = 5;
  assert.equal(c.of("camera").requests, 0);
});

test("mjolnir-hqdn.9: everyone watching is told of every change, after it, with the device; not after they stopped watching", () => {
  const c = new DeviceCounts();
  const a: string[] = [];
  const b: string[] = [];
  const offA = c.watch((k) => void a.push(`${k} ${c.of(k).requests}/${c.of(k).held}`));
  c.watch((k) => void b.push(`${k} ${c.of(k).requests}/${c.of(k).held}`));
  assert.equal(c.watchers, 2);
  c.asked("microphone");
  c.answered("microphone", true);
  c.released("microphone");
  c.asked("screen");
  c.answered("screen", false);
  const all = ["microphone 1/0", "microphone 0/1", "microphone 0/0", "screen 1/0", "screen 0/0"];
  assert.deepEqual(a, all);
  assert.deepEqual(b, all);
  offA();
  assert.equal(c.watchers, 1);
  c.asked("camera");
  assert.deepEqual(a, all, "told nothing more");
  assert.deepEqual(b, [...all, "camera 1/0"]);
});

test("mjolnir-hqdn.9: a wait is called with the last answer for that device, whatever the answer, once, and not before", () => {
  const c = new DeviceCounts();
  const seen: string[] = [];
  assert.equal(c.whenAnswered("camera", () => seen.push("never")), undefined, "nothing outstanding: nothing to wait for");
  assert.equal(c.waiting, 0);
  c.asked("camera");
  c.asked("camera");
  c.asked("microphone");
  assert.equal(typeof c.whenAnswered("camera", () => seen.push("camera")), "function");
  c.whenAnswered("camera", () => seen.push("camera again"));
  c.whenAnswered("microphone", () => seen.push("microphone"));
  assert.equal(c.whenAnswered("screen", () => seen.push("never")), undefined, "by device");
  assert.equal(c.waiting, 3);
  assert.deepEqual([c.cleared("camera"), c.cleared("microphone"), c.cleared("screen")], [0, 0, 0]);
  c.answered("camera", true);
  assert.deepEqual([...seen], [], "one of two answered");
  assert.equal(c.cleared("camera"), 0);
  // Stopping a track is not an answer, and neither is another device's.
  c.released("camera");
  assert.deepEqual([...seen], []);
  c.answered("microphone", false);
  assert.deepEqual(seen, ["microphone"]);
  assert.deepEqual([c.cleared("camera"), c.cleared("microphone")], [0, 1], "by device");
  c.answered("camera", false);
  assert.deepEqual(seen, ["microphone", "camera", "camera again"]);
  assert.equal(c.cleared("camera"), 1);
  assert.equal(c.waiting, 0, "a wait that was called is no longer held");
  // A track that is held is not a request: there is no answer to wait for.
  c.asked("microphone");
  c.answered("microphone", true);
  assert.equal(c.whenAnswered("microphone", () => seen.push("never")), undefined);
  assert.equal(c.cleared("microphone"), 2, "once more for each time the last one is answered");
  // Called once: the next round of requests does not call an old wait again.
  c.asked("camera");
  c.answered("camera", false);
  assert.deepEqual(seen, ["microphone", "camera", "camera again"]);
  // A request that is never answered never calls it: nothing here gives up on the browser.
  c.asked("screen");
  c.whenAnswered("screen", () => seen.push("screen"));
  assert.deepEqual(seen, ["microphone", "camera", "camera again"]);
  assert.equal(c.waiting, 1);
});

test("mjolnir-hqdn.11: a wait that was withdrawn is not held and not called; the others are", () => {
  const c = new DeviceCounts();
  const seen: string[] = [];
  c.asked("screen");
  const go = () => void seen.push("same");
  const first = c.whenAnswered("screen", go)!;
  const second = c.whenAnswered("screen", go)!;
  const third = c.whenAnswered("screen", () => seen.push("third"))!;
  assert.equal(c.waiting, 3, "the same function given twice is two waits");
  first();
  assert.equal(c.waiting, 2, "withdrawn one by one");
  first();
  assert.equal(c.waiting, 2, "withdrawing twice withdraws once");
  third();
  assert.equal(c.waiting, 1);
  // Withdrawing is not an answer: the request is still counted, and nothing is called.
  assert.equal(c.of("screen").requests, 1);
  assert.equal(c.cleared("screen"), 0);
  assert.deepEqual([...seen], []);
  c.answered("screen", false);
  assert.deepEqual(seen, ["same"], "only the wait that was kept");
  assert.equal(c.waiting, 0);
  second();
  assert.equal(c.waiting, 0, "withdrawing after the call does nothing");
  // A wait withdrawn from inside another wait's call is not called in that round either way wrongly:
  // each is called at most once.
  c.asked("camera");
  let stopB: (() => void) | undefined;
  c.whenAnswered("camera", () => {
    seen.push("a");
    stopB?.();
  });
  stopB = c.whenAnswered("camera", () => seen.push("b"));
  c.answered("camera", true);
  assert.deepEqual(seen, ["same", "a", "b"], "taken out before any is called: one call each");
  assert.equal(c.waiting, 0);
});

// ---- mjolnir-hqdn.3: what a sender can know of its own microphone ----

test("mjolnir-hqdn.3: outgoing audio is unknown until a frame is seen, flowing while the count moves, and stalled after five seconds of looks with no new frame", () => {
  assert.deepEqual([OUTGOING_STALLED_MS, OUTGOING_GAP_MS], [5_000, 2_000]);
  const o = new Outgoing();
  assert.equal(o.state, "unknown");
  assert.equal(o.sample(0, 0), "unknown", "an encoder that has produced nothing yet: nothing is known");
  assert.equal(o.sample(1_000, 0), "unknown");
  assert.equal(o.sample(2_000, 50), "flowing");
  assert.equal(o.sample(3_000, 100), "flowing");
  // The count stands still. One second short of five says nothing new; the fifth second says stalled.
  for (const t of [4_000, 5_000, 6_000, 7_000]) assert.equal(o.sample(t, 100), "flowing", `at ${t}`);
  assert.equal(o.sample(8_000, 100), "stalled");
  assert.equal(o.state, "stalled");
  assert.equal(o.sample(9_000, 100), "stalled");
  // One new frame is evidence again, and the five seconds start over.
  assert.equal(o.sample(10_000, 101), "flowing");
  for (const t of [11_000, 12_000, 13_000, 14_000]) assert.equal(o.sample(t, 101), "flowing", `at ${t}`);
  assert.equal(o.sample(15_000, 101), "stalled");
});

test("mjolnir-hqdn.3: an encoder that never produces a frame is stalled after five seconds too, and one already producing at the first look is flowing", () => {
  const never = new Outgoing();
  for (const t of [0, 1_000, 2_000, 3_000, 4_000]) assert.equal(never.sample(t, 0), "unknown", `at ${t}`);
  assert.equal(never.sample(5_000, 0), "stalled");
  const already = new Outgoing();
  assert.equal(already.sample(0, 7), "flowing");
});

test("mjolnir-hqdn.3: a gap between two looks counts for two seconds at most, so a machine that slept has to be seen quiet again", () => {
  const o = new Outgoing();
  o.sample(0, 10);
  // An hour asleep with the count where it was: two seconds of evidence, not an hour.
  assert.equal(o.sample(3_600_000, 10), "flowing");
  assert.equal(o.sample(3_601_000, 10), "flowing");
  assert.equal(o.sample(3_602_000, 10), "flowing");
  assert.equal(o.sample(3_603_000, 10), "stalled", "2 s for the gap and three looks a second apart");
  // Looks that are far apart (a hidden tab's timers) still add up: three of them.
  const hidden = new Outgoing();
  hidden.sample(0, 10);
  assert.equal(hidden.sample(60_000, 10), "flowing");
  assert.equal(hidden.sample(120_000, 10), "flowing");
  assert.equal(hidden.sample(180_000, 10), "stalled");
  // And a hidden tab whose encoder went on is flowing at every look.
  const busy = new Outgoing();
  busy.sample(0, 10);
  assert.equal(busy.sample(60_000, 3_010), "flowing");
  // A clock that went back adds nothing.
  const back = new Outgoing();
  back.sample(10_000, 10);
  for (const t of [9_000, 8_000, 7_000, 6_000, 5_000, 4_000]) assert.equal(back.sample(t, 10), "flowing", `at ${t}`);
  // And takes nothing away: five seconds of looks from there are five seconds.
  for (const t of [5_000, 6_000, 7_000, 8_000]) assert.equal(back.sample(t, 10), "flowing", `at ${t}`);
  assert.equal(back.sample(9_000, 10), "stalled");
});

test("mjolnir-hqdn.3: no count, or a count that went down, is unknown and starts the five seconds again", () => {
  const o = new Outgoing();
  o.sample(0, 10);
  for (const t of [1_000, 2_000, 3_000, 4_000]) o.sample(t, 10);
  // A smaller count is another encoder's.
  assert.equal(o.sample(4_500, 0), "unknown");
  for (const t of [5_500, 6_500, 7_500, 8_500]) assert.equal(o.sample(t, 0), "unknown", `at ${t}`);
  assert.equal(o.sample(9_500, 0), "stalled");
  // An encoder with no count to give: nothing is claimed either way, however long it lasts.
  assert.equal(o.sample(10_000, undefined), "unknown");
  assert.equal(o.sample(60_000, undefined), "unknown");
  assert.equal(o.sample(61_000, 0), "unknown", "and what came before the gap in the count is forgotten");
  for (const t of [62_000, 63_000, 64_000, 65_000]) assert.equal(o.sample(t, 0), "unknown", `at ${t}`);
  assert.equal(o.sample(66_000, 0), "stalled");
});
