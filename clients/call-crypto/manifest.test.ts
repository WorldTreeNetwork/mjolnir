import { test } from "node:test";
import assert from "node:assert/strict";
import {
  encodeManifest,
  ManifestGate,
  metadataDifference,
  parseManifest,
  supportedContext,
  windowFor,
  MANIFEST_LIMITS,
} from "./manifest.ts";
import type { TrackMeta } from "./manifest.ts";

const enc = new TextEncoder();
const b = (s: string) => enc.encode(s);
const meta = (timescale: number | null, maxAgeMs: number | null = null, priority = 0): TrackMeta => ({ timescale, maxAgeMs, priority });
const entry = (t: string, m = '{"timescale":1000,"maxAgeMs":null,"priority":0}') => `"${t}":${m}`;
const err = (s: string | Uint8Array) => {
  const r = parseManifest(typeof s === "string" ? b(s) : s);
  return r.ok ? "ok" : r.error;
};

test("M01 valid v1 snapshot parses with exact metadata", () => {
  const r = parseManifest(b(`{"audio":{"timescale":48000,"maxAgeMs":5000,"priority":-128},"catalog.json":{"timescale":null,"maxAgeMs":null,"priority":127}}`));
  assert.ok(r.ok);
  assert.deepEqual([...r.snapshot], [
    ["audio", { timescale: 48000, maxAgeMs: 5000, priority: -128 }],
    ["catalog.json", { timescale: null, maxAgeMs: null, priority: 127 }],
  ]);
  assert.equal(err("{}"), "ok");
  assert.equal(err(' \n{ "a" : { "priority" : 1 , "maxAgeMs" : 0 , "timescale" : null } } \t'), "ok");
});

test("M02 context/invite version refusal", () => {
  assert.equal(supportedContext("mjolnir-call/v1/fixture/r1/alice", 1), true);
  assert.equal(supportedContext("mjolnir-call/v2/fixture/r1/alice", 1), false);
  assert.equal(supportedContext("mjolnir-call/v1/fixture/r1/alice", 2), false);
  assert.equal(supportedContext("other/v1/x", 1), false);
});

test("M03 16 KiB UTF-8 and 32-entry bounds", () => {
  const names = Array.from({ length: 32 }, (_, i) => `t${i}`);
  assert.equal(err(`{${names.map((n) => entry(n)).join(",")}}`), "ok");
  assert.equal(err(`{${[...names, "t32"].map((n) => entry(n)).join(",")}}`), "too_many_entries");
  const pad = " ".repeat(MANIFEST_LIMITS.bytes - 2);
  assert.equal(err(`{${pad}}`), "ok");
  assert.equal(err(`{${pad} }`), "too_large");
  // Counted in UTF-8 bytes, not UTF-16 code units: 5462 three-byte chars > 16 KiB.
  assert.equal(err(b(`{${"　".repeat(5462)}}`)), "too_large");
  assert.equal(err(new Uint8Array([0x7b, 0xff, 0x7d])), "utf8");
});

test("M04 duplicate keys at both levels", () => {
  assert.equal(err(`{${entry("a")},${entry("a")}}`), "duplicate_key");
  assert.equal(err(`{${entry("a")},${entry("\\u0061")}}`), "duplicate_key");
  assert.equal(err('{"a":{"timescale":1,"timescale":2,"maxAgeMs":null,"priority":0}}'), "duplicate_key");
});

test("M05 names: empty, >15 UTF-8 bytes, lone surrogate, reserved", () => {
  assert.equal(err(`{${entry("")}}`), "bad_name");
  assert.equal(err(`{${entry("a".repeat(15))}}`), "ok");
  assert.equal(err(`{${entry("a".repeat(16))}}`), "bad_name");
  assert.equal(err(`{${entry("éééééééé")}}`), "bad_name"); // 16 bytes, 8 chars
  assert.equal(err(`{${entry("\\ud800")}}`), "bad_name");
  assert.equal(err(`{${entry("bridge.tracks")}}`), "reserved_name");
});

test("M06 entry shape: non-object, extra and missing fields", () => {
  assert.equal(err("[]"), "not_object");
  assert.equal(err('"x"'), "not_object");
  assert.equal(err('{"a":1}'), "not_entry_object");
  assert.equal(err('{"a":[]}'), "not_entry_object");
  assert.equal(err('{"a":{"timescale":1,"maxAgeMs":null,"priority":0,"x":0}}'), "extra_field");
  assert.equal(err('{"a":{"timescale":1,"maxAgeMs":null}}'), "missing_field");
});

test("M07 value types and ranges", () => {
  const v = (t: string, m: string, p: string) => err(`{"a":{"timescale":${t},"maxAgeMs":${m},"priority":${p}}}`);
  assert.equal(v("0", "null", "0"), "bad_value");
  assert.equal(v("-1", "null", "0"), "bad_value");
  assert.equal(v("1.5", "null", "0"), "bad_value");
  assert.equal(v("1e3", "null", "0"), "bad_value");
  assert.equal(v("9007199254740992", "null", "0"), "bad_value");
  assert.equal(v("9007199254740991", "0", "0"), "ok");
  assert.equal(v("1", "-1", "0"), "bad_value");
  assert.equal(v("1", "-0", "0"), "bad_value");
  assert.equal(v("1", "null", "128"), "bad_value");
  assert.equal(v("1", "null", "-129"), "bad_value");
  assert.equal(v("1", "null", "null"), "bad_value");
  assert.equal(v("true", "null", "0"), "bad_value");
  assert.equal(v('"1"', "null", "0"), "bad_value");
  assert.equal(v("01", "null", "0"), "syntax");
});

test("M08 syntax: trailing garbage, BOM, comments, control chars", () => {
  assert.equal(err("{} x"), "syntax");
  assert.equal(err("﻿{}"), "syntax");
  assert.equal(err("{,}"), "syntax");
  assert.equal(err(`{${entry("a")},}`), "syntax");
  assert.equal(err('{"a\nb":{}}'), "syntax");
  assert.equal(err("{/*c*/}"), "syntax");
});

test("M09 atomic: one bad entry rejects the snapshot, gate keeps previous", () => {
  const g = new ManifestGate();
  const good = b(`{${entry("audio")}}`);
  assert.equal(g.offer(10n, 0, good).kind, "applied");
  const r = g.offer(11n, 0, b(`{${entry("video")},${entry("x", '{"timescale":0,"maxAgeMs":null,"priority":0}')}}`));
  assert.deepEqual(r, { kind: "refused", group: 11n, reason: "bad_value" });
  assert.deepEqual([...g.applied!.snapshot.keys()], ["audio"]);
  assert.equal(g.applied!.group, 10n);
});

test("M10 one frame per group: index 1 never applies, including alone after resume", () => {
  const g = new ManifestGate();
  const good = b(`{${entry("audio")}}`);
  assert.deepEqual(g.offer(5n, 1, good), { kind: "refused", group: 5n, reason: "index_nonzero" });
  assert.equal(g.applied, undefined);
  assert.equal(g.offer(5n, 0, good).kind, "applied"); // index 0 of the same group is still undecided
  assert.deepEqual(g.offer(5n, 1, good), { kind: "refused", group: 5n, reason: "index_nonzero" });
});

test("M11 invalid first frame is not rescued; reoffer cannot reset; older/duplicate refused", () => {
  const g = new ManifestGate();
  assert.equal(g.offer(7n, 0, b("{bad")).kind, "refused");
  assert.deepEqual(g.offer(7n, 0, b(`{${entry("a")}}`)), { kind: "refused", group: 7n, reason: "not_newer" });
  assert.equal(g.offer(8n, 0, b(`{${entry("a")}}`)).kind, "applied");
  assert.equal(g.offer(8n, 0, b(`{${entry("b")}}`)).kind, "refused");
  assert.equal(g.offer(3n, 0, b(`{${entry("c")}}`)).kind, "refused");
  // A newer invalid snapshot does not replace the applied one, and still fences its group.
  assert.equal(g.offer(9n, 0, b("[]")).kind, "refused");
  assert.equal(g.offer(9n, 0, b(`{${entry("d")}}`)).kind, "refused");
  assert.deepEqual([...g.applied!.snapshot.keys()], ["a"]);
  assert.equal(g.offer(12n, 0, b(`{${entry("e")}}`)).kind, "applied");
});

test("M12 window: manifest/catalog 0, null media 0, positive scale 120 ms in bigint", () => {
  assert.equal(windowFor("bridge.tracks", meta(1000)), 0n);
  assert.equal(windowFor("catalog.json", meta(1000)), 0n);
  assert.equal(windowFor("video", meta(null)), 0n);
  assert.equal(windowFor("audio", meta(1000)), 120n);
  assert.equal(windowFor("audio", meta(48000)), 5760n);
  assert.equal(windowFor("video", meta(90000)), 10800n);
  assert.equal(windowFor("odd", meta(7)), 0n); // floor(0.84): conservative
  assert.equal(windowFor("big", meta(Number.MAX_SAFE_INTEGER)), (120n * 9007199254740991n) / 1000n);
});

test("M13 metadata_difference reports, never substitutes; null vs lite-06 1000", () => {
  const m = meta(null, null, 0);
  assert.deepEqual(metadataDifference("video", m, { timescale: 1000, maxAgeMs: null, priority: 0 }), {
    kind: "metadata_difference",
    track: "video",
    fields: ["timescale"],
  });
  assert.equal(metadataDifference("video", m, { timescale: null, maxAgeMs: null, priority: 0 }, 0n), undefined);
  // Tracker window fixed at first sight (120 at scale 1000) versus a later null-scale manifest.
  assert.deepEqual(metadataDifference("audio", m, undefined, 120n)?.fields, ["window"]);
  assert.equal(m.timescale, null);
});

test("M14 encode round-trips and refuses what the reader refuses", () => {
  const snap = new Map([["audio", meta(48000, 5000, -1)], ["catalog.json", meta(null)]]);
  const r = parseManifest(encodeManifest(snap));
  assert.ok(r.ok);
  assert.deepEqual([...r.snapshot], [...snap]);
  assert.throws(() => encodeManifest(new Map([["bridge.tracks", meta(1)]])));
  assert.throws(() => encodeManifest(new Map([["a".repeat(16), meta(1)]])));
  assert.throws(() => encodeManifest(new Map([["a", meta(0)]])));
  assert.throws(() => encodeManifest(new Map(Array.from({ length: 33 }, (_, i) => [`t${i}`, meta(1)]))));
});

test("M15 own-property-safe names round-trip: __proto__, constructor, toString, hasOwnProperty", () => {
  const names = ["__proto__", "constructor", "toString", "hasOwnProperty", "prototype", "valueOf"];
  const snap = new Map(names.map((n, i) => [n, meta(1000, null, i)] as const));
  const bytes = encodeManifest(snap);
  const text = new TextDecoder().decode(bytes);
  for (const n of names) assert.ok(text.includes(JSON.stringify(n) + ":"), n);
  const r = parseManifest(bytes);
  assert.ok(r.ok);
  assert.deepEqual([...r.snapshot], [...snap]);
  // Parser side: a duplicate __proto__ key is still a duplicate, not an inherited setter call.
  assert.equal(err(`{${entry("__proto__")},${entry("__proto__")}}`), "duplicate_key");
  assert.equal(err('{"a":{"__proto__":1,"timescale":1,"maxAgeMs":null,"priority":0}}'), "extra_field");
});
