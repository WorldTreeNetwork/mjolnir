import assert from "node:assert/strict";
import test from "node:test";
import { compareAdmission, consumeRoster, createRoom, createRosterParser, validBroadcast } from "../src/room.js";

const B58 = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
function b58encode(bytes) {
  let n = 0n;
  for (const b of bytes) n = (n << 8n) + BigInt(b);
  let text = "";
  while (n > 0n) {
    text = B58[Number(n % 58n)] + text;
    n /= 58n;
  }
  return text;
}
const owner = b58encode(new Uint8Array(32).fill(9));
const openRoot = `t/${owner}/~open/r1`;
const protectedRoot = `t/${owner}/r1`;

function mint(extra = {}) {
  return {
    token: "tok-alice",
    root: openRoot,
    kind: "open",
    expectedRoot: openRoot,
    selfPath: "alice/cam",
    peerPaths: ["bob/cam"],
    retryMs: 1000,
    ...extra,
  };
}

function world(behavior = {}) {
  const calls = [];
  const timers = [];
  const gum = [];
  const pcs = [];
  let cameras = 0;
  let whips = 0;
  const fetchImpl = async (url, init = {}) => {
    calls.push({ url: String(url), method: init.method, body: init.body, auth: init.headers && init.headers.authorization });
    if (behavior.network) throw new Error("down");
    if (String(url).endsWith("/admit")) {
      const body = JSON.parse(init.body);
      const spec = (behavior.admit || {})[`${body.operation}:${body.broadcast}`] || {};
      if (spec.status) return http(spec.status, spec.body || { error: spec.error }, spec.cache ?? "no-store");
      return http(200, {
        root: spec.root || openRoot,
        exp: spec.exp || 1_800_000_000,
        operation: body.operation,
        broadcast: spec.broadcast || body.broadcast,
      }, spec.cache ?? "no-store");
    }
    if (String(url).includes("/whip/")) {
      whips += 1;
      const spec = whips > 1 && behavior.secondWhip ? behavior.secondWhip : (behavior.whip || { status: 201 });
      return sdp(spec);
    }
    if (String(url).includes("/whep/")) return sdp(behavior.whep || { status: 201 });
    if (init.method === "DELETE") return http(behavior.deleteStatus || 204, {}, "no-store");
    throw new Error(url);
  };
  const room = createRoom({
    origin: "http://127.0.0.1:18447",
    fetch: fetchImpl,
    now: () => behavior.now || 1_700_000_000_000,
    schedule(fn, ms) {
      const item = { fn, ms, cleared: false };
      timers.push(item);
      return item;
    },
    clear(item) { item.cleared = true; },
    async getUserMedia() {
      cameras += 1;
      const track = { stopped: false, stop() { track.stopped = true; } };
      gum.push(track);
      if (cameras === 1 && behavior.holdFirst) await behavior.holdFirst;
      return { getTracks: () => [track] };
    },
    createPeerConnection() {
      const pc = {
        connectionState: "new",
        localDescription: null,
        closed: false,
        listeners: [],
        addEventListener(_type, fn) { pc.listeners.push(fn); },
        addTrack() {},
        addTransceiver() {},
        async createOffer() { return { type: "offer", sdp: "v=0\r\n" }; },
        async setLocalDescription(desc) { pc.localDescription = desc; },
        async setRemoteDescription() {
          if (behavior.remoteFail) throw new Error("remote");
          if (behavior.ice === "timeout") return;
          pc.connectionState = "connected";
          for (const fn of pc.listeners) fn();
        },
        close() { pc.closed = true; },
      };
      pcs.push(pc);
      return pc;
    },
  });
  return {
    room, calls, timers, gum, pcs,
    releaseCamera() {},
  };
}

function http(status, body, cache) {
  return {
    ok: status >= 200 && status < 300,
    status,
    headers: { get: (name) => (name.toLowerCase() === "cache-control" ? cache : "") },
    async json() { return body; },
    async text() { return JSON.stringify(body); },
  };
}
function sdp(spec) {
  const headers = { location: "/session/abc", ...(spec.headers || {}) };
  return {
    ok: spec.status >= 200 && spec.status < 300,
    status: spec.status,
    headers: { get: (name) => headers[name.toLowerCase()] || "" },
    async text() { return spec.body || (spec.status === 201 ? "v=0\r\n" : JSON.stringify({ error: spec.error || "setup_failed" })); },
    async json() { return { error: spec.error }; },
  };
}

test("bad paths and a missing token do not fetch", async () => {
  const h = world();
  assert.equal(validBroadcast("../a"), false);
  assert.equal((await h.room.join(mint({ peerPaths: ["https://x/y"] }))).error, "bad_request");
  assert.equal((await h.room.join(mint({ token: "" }))).error, "no_token");
  assert.equal(h.calls.length, 0);
  assert.equal(h.gum.length, 0);
});

test("typed gateway refusals and kind mismatch skip the camera", async () => {
  const closed = world({ admit: { "publish:alice/cam": { status: 403, error: "room_not_open" } } });
  assert.equal((await closed.room.join(mint())).error, "room_not_open");
  assert.equal(closed.gum.length, 0);
  const wrong = world({ admit: { "publish:alice/cam": { root: protectedRoot } } });
  assert.equal((await wrong.room.join(mint())).error, "unexpected_root");
  assert.equal(wrong.pcs.length, 0);
  assert.equal(compareAdmission(openRoot, "open", { token: "t", root: openRoot }, { token: "t", root: openRoot }).error, "kind_mismatch");
  const omitted = world();
  assert.equal((await omitted.room.join(mint({ kind: undefined }))).error, "kind_mismatch");
  assert.equal(omitted.gum.length, 0);
});

test("expired-on-arrival does not construct a peer connection", async () => {
  const h = world({ admit: { "publish:alice/cam": { exp: 10 } } });
  assert.equal((await h.room.join(mint())).error, "bad_token");
  assert.equal(h.gum.length, 0);
  assert.equal(h.pcs.length, 0);
});

test("a committed join retries not_started and keeps the local track", async () => {
  const h = world({ whep: { status: 409, error: "not_started", headers: { location: "" } } });
  assert.equal((await h.room.join(mint())).ok, true);
  assert.equal(h.room.status().peers["bob/cam"].empty, true);
  assert.equal(h.gum[0].stopped, false);
  assert.equal(h.timers.some((item) => item.ms === 1000), true);
  const before = h.calls.filter((call) => call.url.includes("/whep/")).length;
  h.timers.find((item) => item.ms === 1000).fn();
  await new Promise((resolve) => setImmediate(resolve));
  assert.ok(h.calls.filter((call) => call.url.includes("/whep/")).length > before);
});

test("whip refusal stops tracks and peer connections", async () => {
  const h = world({ whip: { status: 403, error: "bad_token", headers: { location: "" } } });
  assert.equal((await h.room.join(mint())).error, "bad_token");
  assert.equal(h.gum.every((track) => track.stopped), true);
  assert.equal(h.pcs.every((pc) => pc.closed), true);
});

test("a failed replacement leaves the incumbent session", async () => {
  const h = world({ secondWhip: { status: 403, error: "forbidden", headers: { location: "" } } });
  assert.equal((await h.room.join(mint({ peerPaths: [] }))).ok, true);
  const before = h.room.status().sessions.slice();
  assert.equal((await h.room.replace(mint({ peerPaths: [] }))).error, "forbidden");
  assert.deepEqual(h.room.status().sessions, before);
  assert.equal(h.room.status().incumbent > 0, true);
});

test("a late camera from the superseded attempt is stopped", async () => {
  let release;
  const gate = new Promise((resolve) => { release = resolve; });
  const h = world({ holdFirst: gate });
  const first = h.room.join(mint({ peerPaths: [] }));
  await new Promise((resolve) => setImmediate(resolve));
  const replaced = h.room.replace(mint({ peerPaths: [], token: "tok-next" }));
  await new Promise((resolve) => setImmediate(resolve));
  release();
  const [firstResult, nextResult] = await Promise.all([first, replaced]);
  assert.equal(nextResult.ok, true);
  assert.equal(firstResult.ok, false);
  assert.equal(h.gum[0].stopped, true);
  assert.equal(h.room.status().tracks, 1);
});

test("the previous expiry timer does not close the new generation", async () => {
  const h = world();
  await h.room.join(mint({ peerPaths: [] }));
  const oldTimer = h.timers.at(-1);
  await h.room.replace(mint({ peerPaths: [], token: "tok-next" }));
  const live = h.pcs.filter((pc) => !pc.closed).length;
  oldTimer.fn();
  assert.equal(h.pcs.filter((pc) => !pc.closed).length, live);
});

test("teardown deletes with the admitting bearer and refuses a foreign location", async () => {
  const h = world({ whip: { status: 201, headers: { location: "https://evil.example/session/abc" } } });
  assert.equal((await h.room.join(mint({ peerPaths: [] }))).error, "setup_failed");
  const ok = world();
  await ok.room.join(mint({ peerPaths: [] }));
  await ok.room.teardown();
  const deleted = ok.calls.filter((call) => call.method === "DELETE");
  assert.equal(deleted.length, 1);
  assert.equal(deleted[0].auth, "Bearer tok-alice");
  assert.equal(deleted[0].url, "http://127.0.0.1:18447/session/abc");
  assert.equal(ok.room.status().pcs, 0);
});

test("codec failure does not schedule a retry", async () => {
  const h = world({ whep: { status: 409, error: "codec_unavailable", headers: { location: "" } } });
  // codec_unavailable is 409 in the contract table but the gateway uses 409 for that code too.
  assert.equal((await h.room.join(mint())).ok, true);
  assert.equal(h.room.status().peers["bob/cam"].failed, true);
  assert.equal(h.timers.some((item) => item.ms === 1000), false);
});

test("network failure is setup_failed with no camera", async () => {
  const h = world({ network: true });
  assert.equal((await h.room.join(mint())).error, "setup_failed");
  assert.equal(h.gum.length, 0);
});

test("roster parser applies a whole snapshot and rejects a delta before it", () => {
  const parser = createRosterParser();
  const early = consumeRoster(parser, "event: present\ndata: \"alice/cam\"\n\n");
  assert.equal(early.length, 0);
  assert.equal(parser.invalid, true);
  const good = createRosterParser();
  const split = "event: snapshot\ndata: [\"alice/cam.main\",\"bob/cäm\"]\n\n";
  assert.deepEqual(consumeRoster(good, split.slice(0, 10)), []);
  const frames = consumeRoster(good, split.slice(10));
  assert.equal(frames[0].event, "snapshot");
  assert.deepEqual(frames[0].data, ["alice/cam.main", "bob/cäm"]);
  const gone = consumeRoster(good, "event: absent\ndata: \"alice/cam.main\"\n\n");
  assert.equal(gone[0].data, "alice/cam.main");
  assert.deepEqual(good.members, ["bob/cäm"]);
  const hidden = createRosterParser();
  consumeRoster(hidden, "event: snapshot\ndata: [\"alice/.hidden\"]\n\n");
  assert.equal(hidden.invalid, true);
  assert.deepEqual(hidden.members, []);
});

test("CRLF snapshot and a comment heartbeat stay valid", () => {
  const parser = createRosterParser();
  const wire = "event: snapshot\r\ndata: [\"bob/cam\"]\r\n\r\n: heartbeat\n\n";
  let applied = [];
  for (const ch of wire) applied = applied.concat(consumeRoster(parser, ch));
  assert.equal(parser.invalid, false);
  assert.equal(parser.snapshot, true);
  assert.deepEqual(parser.members, ["bob/cam"]);
  assert.equal(applied.length, 1);
});

test("overlong suffixes and C1 controls are not roster members", () => {
  const over = createRosterParser();
  consumeRoster(over, `event: snapshot\ndata: ${JSON.stringify(["x".repeat(4097)])}\n\n`);
  assert.equal(over.invalid, true);
  const c1 = createRosterParser();
  consumeRoster(c1, `event: snapshot\ndata: ${JSON.stringify(["bob/\u0085cam"])}\n\n`);
  assert.equal(c1.invalid, true);
});

function sseRoom(options = {}) {
  const calls = [];
  const pcs = [];
  const timers = [];
  const streams = [];
  const room = createRoom({
    origin: "http://127.0.0.1:9",
    onRemoteTrack: options.onRemoteTrack,
    now: () => 1_700_000_000_000,
    schedule(fn, ms) { const t = { fn, ms }; timers.push(t); return t; },
    clear(t) { t.cleared = true; },
    fetch: async (url, init) => {
      calls.push({ url, init });
      if (String(url).endsWith("/roster")) {
        let controller;
        const body = new ReadableStream({ start(c) { controller = c; } });
        streams.push({ controller, signal: init.signal });
        return new Response(body, { status: 200, headers: { "content-type": "text/event-stream", "cache-control": "no-store" } });
      }
      if (String(url).endsWith("/admit")) {
        const intent = JSON.parse(init.body);
        if (options.admit) await options.admit(intent);
        return new Response(JSON.stringify({ ...intent, root: openRoot, exp: 1_800_000_000 }), { status: 200, headers: { "cache-control": "no-store" } });
      }
      if (init.method === "DELETE") return new Response(null, { status: 204 });
      return new Response("v=0\r\n", { status: 201, headers: { location: `/session/s${calls.length}`, "cache-control": "no-store" } });
    },
    async getUserMedia() { return { getTracks: () => [{ stop() {} }] }; },
    createPeerConnection() {
      const pc = { closed: false, connectionState: "new", addTrack() {}, addTransceiver() {}, addEventListener() {}, removeEventListener() {}, async createOffer() { return { type: "offer", sdp: "v=0" }; }, async setLocalDescription(d) { this.localDescription = d; }, async setRemoteDescription() { this.connectionState = "connected"; }, close() { this.closed = true; } };
      pcs.push(pc);
      if (options.pc) options.pc(pc, pcs.length);
      return pc;
    },
  });
  return { room, calls, pcs, timers, streams, send(text, index = 0) { streams[index].controller.enqueue(new TextEncoder().encode(text)); } };
}

const discoveredMint = { ...mint({ peerPaths: [] }), token: "tok-cara" };
const sse = (name, data) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`;

test("snapshot members are admitted and played", async () => {
  const h = sseRoom();
  await h.room.join(discoveredMint);
  h.send(sse("snapshot", ["bob/cam"]));
  await new Promise((r) => setImmediate(r));
  const admits = h.calls.filter((c) => String(c.url).endsWith("/admit") && JSON.parse(c.init.body).broadcast === "bob/cam");
  assert.equal(admits.length, 1);
  assert.equal(h.pcs.length, 2);
});

test("a live present stores the admission before the peer connection", async () => {
  const h = sseRoom();
  await h.room.join(discoveredMint);
  h.send(sse("snapshot", []) + sse("present", "bob/cam"));
  await new Promise((r) => setImmediate(r));
  assert.equal(h.pcs.length, 2);
  assert.equal(h.room.status().peers["bob/cam"].failed, false);
});

test("roster reset aborts the old response", async () => {
  const h = sseRoom();
  await h.room.join(discoveredMint);
  h.send(sse("snapshot", []) + sse("reset", {}));
  await new Promise((r) => setImmediate(r));
  assert.equal(h.streams[0].signal.aborted, true);
});

test("roster EOF schedules recovery while admission is still pending", async () => {
  let release;
  const wait = new Promise((r) => { release = r; });
  const h = sseRoom({ admit: (intent) => (intent.operation === "subscribe" ? wait : undefined) });
  await h.room.join(discoveredMint);
  h.send(sse("snapshot", []) + sse("present", "bob/cam"));
  await new Promise((r) => setImmediate(r));
  h.streams[0].controller.close();
  await new Promise((r) => setImmediate(r));
  assert.ok(h.timers.some((t) => t.ms === 200));
  release();
});

const tick = () => new Promise((r) => setImmediate(r));

test("absence during a held offer does not post and closes that pc", async () => {
  let release;
  const wait = new Promise((r) => { release = r; });
  const h = sseRoom({ pc: (pc, n) => { if (n === 2) pc.createOffer = async () => { await wait; return { type: "offer", sdp: "v=0" }; }; } });
  await h.room.join(discoveredMint);
  h.send(sse("snapshot", ["bob/cam"]));
  await tick();
  h.send(sse("absent", "bob/cam"));
  await tick();
  release();
  await tick();
  await tick();
  assert.equal(h.calls.filter((c) => String(c.url).includes("/whep")).length, 0);
  assert.equal(h.pcs[1].closed, true);
});

test("reset retires a held negotiation before the retry timer", async () => {
  let release;
  const wait = new Promise((r) => { release = r; });
  const h = sseRoom({ pc: (pc, n) => { if (n === 2) pc.createOffer = async () => { await wait; return { type: "offer", sdp: "v=0" }; }; } });
  await h.room.join(discoveredMint);
  h.send(sse("snapshot", ["bob/cam"]));
  await tick();
  h.send(sse("reset", {}));
  await tick();
  release();
  await tick();
  await tick();
  assert.equal(h.calls.filter((c) => String(c.url).includes("/whep")).length, 0);
});

test("a retired admission cannot create the replacement peer connection", async () => {
  const releases = [];
  const h = sseRoom({ admit: (intent) => (intent.operation === "subscribe" ? new Promise((r) => releases.push(r)) : undefined) });
  await h.room.join(discoveredMint);
  h.send(sse("snapshot", ["bob/cam"]));
  await tick();
  h.send(sse("absent", "bob/cam") + sse("present", "bob/cam"));
  await tick();
  assert.equal(releases.length, 2);
  releases[0]();
  await tick();
  assert.equal(h.pcs.length, 1);
  releases[1]();
  await tick();
  await tick();
  assert.equal(h.pcs.length, 2);
});

test("an old track callback does not target the replacement peer", async () => {
  const seen = [];
  const h = sseRoom({ onRemoteTrack: (...args) => seen.push(args) });
  await h.room.join(discoveredMint);
  h.send(sse("snapshot", ["bob/cam"]));
  await tick();
  await tick();
  const old = h.pcs[1];
  h.send(sse("absent", "bob/cam") + sse("present", "bob/cam"));
  await tick();
  await tick();
  old.ontrack({ track: { kind: "video" } });
  assert.equal(seen.length, 0);
});

test("roster bounds use utf-8 bytes and json payload caps", () => {
  const wide = createRosterParser();
  consumeRoster(wide, sse("snapshot", ["é".repeat(2100)]));
  assert.equal(wide.invalid, true);
  const snap = createRosterParser();
  consumeRoster(snap, "event: snapshot\ndata: " + " ".repeat(524287) + "[]\n\n");
  assert.equal(snap.invalid, true);
  const delta = createRosterParser();
  consumeRoster(delta, sse("snapshot", []));
  consumeRoster(delta, "event: present\ndata: " + " ".repeat(8194) + "\"bob/cam\"\n\n");
  assert.equal(delta.invalid, true);
  const rooted = createRosterParser("t/o/~open/room");
  const deep = Array.from({ length: 30 }, (_, i) => `s${i}`).join("/");
  consumeRoster(rooted, sse("snapshot", [deep]));
  assert.equal(rooted.invalid, true);
  for (const input of [sse("present", "bob/cam"), sse("snapshot", {}), sse("snapshot", ["bob/cam", "bob/cam"]), sse("snapshot", []) + sse("snapshot", []), sse("unknown", {}), "event: snapshot\ndata: [\n\n"]) {
    const parser = createRosterParser();
    consumeRoster(parser, input);
    assert.equal(parser.invalid, true, input);
  }
});

test("truncated utf-8 at roster eof invalidates", async () => {
  const h = sseRoom();
  await h.room.join(discoveredMint);
  h.send(sse("snapshot", []));
  await tick();
  h.streams[0].controller.enqueue(Uint8Array.from([0xc3]));
  h.streams[0].controller.close();
  await tick();
  assert.equal(h.streams[0].signal.aborted, true);
  assert.ok(h.timers.some((t) => t.ms === 200));
});
