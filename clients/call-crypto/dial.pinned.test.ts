// Reconnect r3 step S4 (§4.2 D1–D5, §6 A1a–d, gate F5 of §7a): page/dial.ts on the pinned @moq/net.
// Real `connect` and `accept` run the lite-06 wire over the pin's in-memory transport pair; what
// differs from the page is only that `connect` is handed the pair's client end. The feed is S3's,
// collected from the line as the supervised core will. No network, browser, relay or codec.
import "./test-writable-signal.ts"; // side-effect import (a named import would be elided)
import { test } from "node:test";
import assert from "node:assert/strict";
import { Connection, Error as NetErrors, Origin, Path, SessionCode, StreamCode, Time } from "@moq/net";
import { Duration } from "@moq/clock";
import { accept } from "./node_modules/@moq/net/src/connection/index.ts";
import { createMockTransportPair, manual } from "./node_modules/@moq/net/src/mock.ts";
import { usable, type Dialed, type Transport } from "./call/dial.ts";
import { collect, Feed, Opaques } from "./call/feed.ts";
import { causeOf, dialer, type DialDeps, type Line } from "./page/dial.ts";
import { DecryptBridge, EncryptBridge, followConnector } from "./bridge.ts";
import { InstancePolicy } from "./reader-policy.ts";
import { cred, enc, follow, LABEL, readFrames, sleep, SUB, until } from "./pinned-support.ts";

const URL_ = "https://relay.example/room?jwt=SENTINEL-TOKEN";
const LITE = "moq-lite-06";
const LIMIT = 10_000;
const SENTINEL = "SENTINEL-REASON";
type Pair = ReturnType<typeof createMockTransportPair>;
type Props = Parameters<typeof Connection.connect>[0];

/** The pin's `connect` over one end of a pair, recording what the adapter passed. */
const over = (pair: Pair, seen: Props[] = []): NonNullable<DialDeps["connect"]> => (props) => {
  seen.push(props);
  return Connection.connect({ ...props, transport: pair.client }).then(undrained);
};
/** One attempt's parts, new for each. */
const attempt = () => ({ input: new Origin.Producer(), output: new Origin.Producer(), abort: new AbortController() });
type Attempt = ReturnType<typeof attempt>;
const dial = (deps: DialDeps, a: Attempt, timeoutMs = LIMIT) => dialer(deps)(URL_, { input: a.input, output: a.output, signal: a.abort.signal, timeoutMs });
const line = (d: Dialed<Line>): Line => {
  assert.ok(d.ok, "the dial resolved with a line");
  return d.transport;
};
const isClosed = (o: Origin.Producer) => o.closed.peek() !== undefined;
/** A graceful close drains for up to a second: `asked` counts the times the adapter wanted one. */
let asked = 0;
function undrained<S extends { close(): Promise<void> }>(session: S): S {
  const close = session.close.bind(session);
  session.close = () => (asked++, close());
  return session;
}
/** `p`'s value if it settles soon, else "pending". */
const soon = (p: Promise<unknown>, n = 60) => Promise.race([p, sleep(n).then(() => "pending" as const)]);

/** The feed of a line, as the core collects it. */
async function feedOf(l: Line) {
  const c = cred();
  const feed = new Feed({ opaques: new Opaques(async () => String(await c.path("call")), { set: (fn, n) => setTimeout(fn, n), clear: (h) => clearTimeout(h as any) }), removed: () => false });
  collect(l.announcements(), feed);
  return feed;
}
/** The far end of a pair: what the relay says is `says`, what it hears lands in `hears`. */
async function relay(pair: Pair) {
  const says = new Origin.Producer();
  const hears = new Origin.Producer();
  const session = await accept({ url: new URL(URL_), transport: pair.server, publish: says.consume(), consume: hears });
  return { says, hears, session };
}
/** The paths an origin has now, and as they change. */
function listing(o: Origin.Producer) {
  const now = new Set<string>();
  const ever: string[] = [];
  const ann = o.announced();
  void (async () => {
    for (let e = await ann.next(); e; e = await ann.next()) {
      if (e.kind === "present" || e.kind === "available") now.add(String(e.prefix)), ever.push(String(e.prefix));
      else now.delete(String(e.prefix));
    }
  })().catch(() => {});
  return { now, ever, close: () => ann.close() };
}

// ---- A1a: causes ----

const CODES: [string, number, string][] = [
  ["Cancel", SessionCode.Cancel, "lost"],
  ["Internal", SessionCode.Internal, "lost"],
  ["Unauthorized", SessionCode.Unauthorized, "refused"],
  ["ProtocolViolation", SessionCode.ProtocolViolation, "lost"],
  ["TooManyRequests", SessionCode.TooManyRequests, "busy"],
  ["GoawayTimeout", SessionCode.GoawayTimeout, "lost"],
  ["Timeout", SessionCode.Timeout, "lost"],
  ["Version", SessionCode.Version, "incompatible"],
  ["MalformedAuthToken", SessionCode.MalformedAuthToken, "refused"],
  ["Expired", SessionCode.Expired, "expired"],
  ["Unsupported", SessionCode.Unsupported, "lost"],
  ["application 64", SessionCode(64), "lost"],
];

test("A1a each close code of a live session is its cause, read synchronously and by the promise; the reason goes nowhere", { timeout: 30_000 }, async () => {
  for (const [name, code, cause] of CODES) {
    const pair = createMockTransportPair(LITE);
    const a = attempt();
    const [d] = await Promise.all([dial({ connect: over(pair) }, a), relay(pair)]);
    const l = line(d);
    assert.equal(l.ended(), undefined, `${name}: open`);
    let changes = 0;
    l.onChange(() => changes++);
    pair.server.close({ closeCode: code, reason: SENTINEL });
    assert.equal(await l.closed, cause, name);
    assert.equal(l.ended(), cause, `${name}: ended()`);
    assert.ok(changes > 0, `${name}: the change was announced`);
    await until(() => !l.discovering(), `${name}: nothing is discovered on a session that is gone`);
    l.close();
    assert.equal(l.ended(), cause, `${name}: our close afterwards does not change what the relay said`);
  }
});

test("A1a each code at a failed dial, a refusal during SETUP on the real connect included; a stream error with the same number, our own error with a session code, a timeout and a plain object are lost", { timeout: 30_000 }, async () => {
  const table: [string, unknown, string][] = [
    ...CODES.map(([n, code, cause]): [string, unknown, string] => [n, new NetErrors.Session(code as any, { reason: SENTINEL }), cause]),
    // The registries are disjoint: every number that means something in the session's, as a stream's.
    ...[SessionCode.Unauthorized, SessionCode.MalformedAuthToken, SessionCode.Expired, SessionCode.TooManyRequests, SessionCode.Version].map((code): [string, unknown, string] => [`stream ${code}`, new NetErrors.Stream(code as any, { reason: SENTINEL }), "lost"]),
    ["stream Unauthorized", new NetErrors.Stream(StreamCode.Unauthorized), "lost"],
    ["our ProtocolViolation", new NetErrors.ProtocolViolation(SENTINEL, { code: SessionCode.Version }), "lost"],
    ["timeout", new NetErrors.ConnectTimeout(Duration.millis(1)), "lost"],
    ["wrapped", new Error(SENTINEL, { cause: new NetErrors.Session(SessionCode.Unauthorized) }), "lost"],
    ["look-alike", { name: "Session", code: SessionCode.Unauthorized }, "lost"],
    ["nothing", undefined, "lost"],
  ];
  for (const [name, error, cause] of table) {
    const a = attempt();
    const d = await dial({ connect: () => Promise.reject(error) }, a);
    assert.deepEqual(d, { ok: false, cause }, name);
    assert.ok(isClosed(a.input) && isClosed(a.output), `${name}: a failed dial holds nothing`);
  }
  assert.equal(causeOf(null), "lost", "a clean close");
  // The real connect, on a version that waits for the peer's SETUP: the relay closes instead.
  const pair = createMockTransportPair("moql");
  const a = attempt();
  const d = dial({ connect: over(pair) }, a);
  await sleep(5);
  pair.server.close({ closeCode: SessionCode.Unauthorized, reason: SENTINEL });
  assert.deepEqual(await d, { ok: false, cause: "refused" });
});

test("A1a our own abort is lost whatever it is given as its reason, and an address that is no URL fails without throwing", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair("moql"); // nobody answers its SETUP
  const a = attempt();
  const d = dial({ connect: over(pair) }, a);
  await sleep(5);
  a.abort.abort(new NetErrors.Session(SessionCode.Unauthorized));
  assert.deepEqual(await d, { ok: false, cause: "lost" });
  assert.notEqual(await soon(pair.server.closed), "pending", "what it had opened is closed");
  const b = attempt();
  assert.deepEqual(await dialer()("not a url", { ...b, signal: b.abort.signal, timeoutMs: LIMIT }), { ok: false, cause: "lost" });
  assert.ok(isClosed(b.input) && isClosed(b.output));
});

// ---- A1b: one limit ----

test("A1b the signal and the 10 s are the pin's: at 9 999 ms the dial is pending, at 10 000 ms it has failed, what it opened is closed, and a limit already spent dials nothing", { timeout: 30_000 }, async () => {
  const clock = manual();
  try {
    const pair = createMockTransportPair("moql"); // nobody answers its SETUP
    const seen: Props[] = [];
    const a = attempt();
    let out: Dialed<Line> | undefined;
    const d = dial({ connect: over(pair, seen), now: () => 0 }, a).then((v) => (out = v));
    await clock.advance(Duration.millis(9_999));
    assert.equal(out, undefined);
    assert.equal(seen[0]!.signal, a.abort.signal);
    assert.equal(seen[0]!.timeout!.asMillis(), LIMIT);
    assert.deepEqual(seen[0]!.websocket, { enabled: false });
    await clock.advance(Duration.millis(1));
    await d;
    assert.deepEqual(out, { ok: false, cause: "lost" });
    await pair.server.closed;
    assert.ok(isClosed(a.input) && isClosed(a.output));
    // Zero is "wait for ever" to the pin, and to the attempt "no time left".
    for (const left of [0, -1, Number.NaN, Number.POSITIVE_INFINITY]) {
      const b = attempt();
      assert.deepEqual(await dial({ connect: over(pair, seen) }, b, left), { ok: false, cause: "lost" });
      assert.ok(isClosed(b.input) && isClosed(b.output));
    }
    const c = attempt();
    c.abort.abort();
    assert.deepEqual(await dial({ connect: over(pair, seen) }, c), { ok: false, cause: "lost" });
    assert.equal(seen.length, 1, "none of those reached the pin");
  } finally {
    clock[Symbol.dispose]();
  }
});

test("A1b a session that comes after the limit, or after the abort, though no timer was dispatched: aborted, not drained, and not a line", { timeout: 30_000 }, async () => {
  for (const why of ["limit", "abort"] as const) {
    const pair = createMockTransportPair(LITE);
    let at = 0;
    const a = attempt();
    let session: Awaited<ReturnType<typeof Connection.connect>> | undefined;
    const late: DialDeps["connect"] = async (props) => {
      session = undrained(await Connection.connect({ ...props, signal: undefined, timeout: Duration.ZERO, transport: pair.client }));
      if (why === "limit") at = LIMIT;
      else a.abort.abort();
      return session;
    };
    const [d] = await Promise.all([dial({ connect: late, now: () => at }, a), relay(pair)]);
    assert.deepEqual(d, { ok: false, cause: "lost" }, why);
    assert.equal(await soon(session!.closed as unknown as Promise<unknown>), null, `${why}: the session is over at once`);
    assert.ok(isClosed(a.input) && isClosed(a.output), why);
  }
  assert.equal(asked, 0, "no session was drained");
  // One millisecond earlier it is a line.
  const pair = createMockTransportPair(LITE);
  let at = 0;
  const a = attempt();
  const [d] = await Promise.all([dial({ connect: (p) => over(pair)(p).finally(() => (at = LIMIT - 1)), now: () => at }, a), relay(pair)]);
  line(d).close();
});

// ---- A1c: synced is not usable ----

/** Hold back every stream the relay's end opens one way: its SETUP is on the first. */
function holdSetup(pair: Pair) {
  const open = pair.server.createUnidirectionalStream.bind(pair.server);
  let release!: () => void;
  const gate = new Promise<void>((r) => (release = r));
  pair.server.createUnidirectionalStream = async (o) => (await gate, open(o));
  return release;
}
/** Make every request the client opens resettable by "the relay" from the test. */
function resettable(pair: Pair) {
  const open = pair.client.createBidirectionalStream.bind(pair.client);
  const resets: (() => void)[] = [];
  let now = false;
  pair.client.createBidirectionalStream = async (o) => {
    const s = await open(o);
    let ctl!: ReadableStreamDefaultController<Uint8Array>;
    const readable = new ReadableStream<Uint8Array>({ start: (c) => void (ctl = c) });
    const reset = () => {
      try {
        ctl.error(Object.assign(new Error("reset stream"), { source: "stream", streamErrorCode: StreamCode.Internal }));
      } catch {
        // over already
      }
    };
    resets.push(reset);
    if (now) reset();
    void (async () => {
      const r = (s.readable as ReadableStream<Uint8Array>).getReader();
      for (let x = await r.read(); !x.done; x = await r.read()) ctl.enqueue(x.value);
      ctl.close();
    })().catch(() => {});
    return { readable, writable: s.writable } as WebTransportBidirectionalStream;
  };
  return { atOnce: () => void (now = true), all: () => resets.forEach((r) => r()) };
}
const facts = (l: Line, f: Feed) => ({ ended: l.ended(), setup: l.setup(), discovering: l.discovering(), synced: f.synced });

test("A1c the normal pair becomes usable, once all of it is there, and a clean end takes that back", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair(LITE);
  const a = attempt();
  const d = dial({ connect: over(pair) }, a);
  const l = line(await d);
  const feed = await feedOf(l);
  assert.equal(usable(l, feed), false, "nothing has been heard of the relay yet");
  const r = await relay(pair);
  await until(() => usable(l, feed), "usable");
  assert.deepEqual(facts(l, feed), { ended: undefined, setup: true, discovering: true, synced: true });
  // Each of the feed's own two conditions, on a line that is otherwise fine.
  feed.close();
  assert.equal(usable(l, feed), false, "a closed feed");
  const other = await feedOf(l);
  await until(() => usable(l, other), "usable with a second feed");
  other.end("failed");
  assert.equal(usable(l, other), false, "a feed that is over");
  const third = await feedOf(l);
  await until(() => usable(l, third), "usable with a third feed");
  r.session.abort();
  await l.closed;
  assert.equal(usable(l, third), false);
  assert.equal(l.ended(), "lost");
  l.close();
});

test("A1c a peer that never answers is never usable, and one that ends before its SETUP is not usable at any change", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair(LITE);
  const a = attempt();
  const l = line(await dial({ connect: over(pair) }, a));
  const feed = await feedOf(l);
  const seen: boolean[] = [];
  l.onChange(() => seen.push(usable(l, feed)));
  await sleep(150);
  assert.deepEqual(facts(l, feed), { ended: undefined, setup: false, discovering: true, synced: false });
  pair.server.close({ closeCode: SessionCode.TooManyRequests, reason: SENTINEL });
  assert.equal(await l.closed, "busy");
  await sleep(20);
  assert.ok(seen.length > 0 && seen.every((x) => !x), `never usable: ${seen}`);
  l.close();
});

test("A1c synced with SETUP still pending is not usable; it becomes usable when SETUP comes, and says so", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair(LITE);
  const release = holdSetup(pair);
  const a = attempt();
  const [d, r] = await Promise.all([dial({ connect: over(pair) }, a), relay(pair)]);
  const l = line(d);
  const feed = await feedOf(l);
  await until(() => feed.synced, "synced");
  await sleep(50);
  assert.deepEqual(facts(l, feed), { ended: undefined, setup: false, discovering: true, synced: true });
  assert.equal(usable(l, feed), false);
  let told = 0;
  l.onChange(() => usable(l, feed) && told++);
  release();
  await until(() => told > 0, "told that it is usable");
  l.close();
  r.session.abort();
});

test("A1c synced with the discovery response reset is not usable, though SETUP is complete and feed and session read open; at no change was it", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair(LITE);
  resettable(pair).atOnce();
  const a = attempt();
  const [d, r] = await Promise.all([dial({ connect: over(pair) }, a), relay(pair)]);
  const l = line(d);
  const seen: boolean[] = [];
  const stream = l.announcements();
  const c = cred();
  const feed = new Feed({ opaques: new Opaques(async () => String(await c.path("call")), { set: (fn, n) => setTimeout(fn, n), clear: (h) => clearTimeout(h as any) }), removed: () => false });
  collect(stream, feed);
  l.onChange(() => seen.push(usable(l, feed)));
  // Also in the step in which the stream says it is synced, which is when the core would look.
  stream.onSynced(() => seen.push(usable(l, feed)));
  await until(() => feed.synced && l.setup(), "synced, and SETUP read");
  await sleep(50);
  assert.deepEqual(facts(l, feed), { ended: undefined, setup: true, discovering: false, synced: true });
  assert.equal(feed.ended, undefined, "the feed does not say so itself");
  assert.equal(usable(l, feed), false);
  assert.ok(seen.length > 0 && seen.every((x) => !x), `never usable: ${seen}`);
  l.close();
  r.session.abort();
});

test("A1c discovery that is lost on a usable line is told while the session stays open", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair(LITE);
  const relayStreams = resettable(pair);
  const a = attempt();
  const [d, r] = await Promise.all([dial({ connect: over(pair) }, a), relay(pair)]);
  const l = line(d);
  const feed = await feedOf(l);
  await until(() => usable(l, feed), "usable");
  const seen: unknown[] = [];
  l.onChange(() => {
    seen.push([l.discovering(), l.ended()]);
    throw new Error("a listener's own fault"); // reaches nobody, and keeps no other listener waiting
  });
  let second = 0;
  const off = l.onChange(() => second++);
  relayStreams.all();
  await until(() => seen.length > 0, "told");
  assert.deepEqual(seen.at(-1), [false, undefined]);
  assert.equal(second, seen.length);
  assert.equal(usable(l, feed), false);
  off();
  l.close();
  assert.equal(await l.closed, "lost");
  assert.equal(second, 1, "a disposed listener, and a closed line, hear nothing");
  assert.equal(seen.length, 1);
  r.session.abort();
});

test("A1c a listener that closes the line, or drops a later listener, stops the rest of that dispatch", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair(LITE);
  const relayStreams = resettable(pair);
  const a = attempt();
  const [d, r] = await Promise.all([dial({ connect: over(pair) }, a), relay(pair)]);
  const l = line(d);
  const feed = await feedOf(l);
  await until(() => usable(l, feed), "usable");
  let closedFrom = 0;
  let afterClose = 0;
  l.onChange(() => {
    closedFrom++;
    l.close();
  });
  l.onChange(() => afterClose++);
  relayStreams.all();
  await until(() => closedFrom > 0, "the first listener ran");
  assert.equal(l.ended(), "lost");
  assert.equal(afterClose, 0, "a listener registered after the one that closed hears nothing");
  // The same dispatch rule without close: dropping the next listener skips it.
  const pair2 = createMockTransportPair(LITE);
  const relay2 = resettable(pair2);
  const [d2, r2] = await Promise.all([dial({ connect: over(pair2) }, attempt()), relay(pair2)]);
  const l2 = line(d2);
  const feed2 = await feedOf(l2);
  await until(() => usable(l2, feed2), "usable");
  let dropped = 0;
  let off = () => {};
  l2.onChange(() => off());
  off = l2.onChange(() => dropped++);
  relay2.all();
  await until(() => l2.discovering() === false, "discovery lost");
  assert.equal(dropped, 0, "a listener removed by an earlier one in this dispatch does not run");
  l2.close();
  r.session.abort();
  r2.session.abort();
});

test("A1c a typed close that comes after discovery was lost is still the cause, as long as the line was not closed", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair(LITE);
  const relayStreams = resettable(pair);
  const a = attempt();
  const [d] = await Promise.all([dial({ connect: over(pair) }, a), relay(pair)]);
  const l = line(d);
  const feed = await feedOf(l);
  await until(() => usable(l, feed), "usable");
  let kept = 0;
  let disposed = 0;
  l.onChange(() => kept++);
  const off = l.onChange(() => disposed++);
  relayStreams.all();
  await until(() => !l.discovering(), "discovery lost");
  await until(() => kept > 0, "told");
  assert.equal(l.ended(), undefined, "no cause yet");
  const before = [kept, disposed];
  off();
  pair.server.close({ closeCode: SessionCode.Expired, reason: SENTINEL });
  assert.equal(await l.closed, "expired");
  assert.equal(l.ended(), "expired");
  await until(() => kept > before[0]!, "told of the end");
  assert.equal(disposed, before[1], "a disposed listener is not");
  l.close();
});

test("A1c usable needs each of its six facts, alone: taking any one away is enough", async () => {
  const feed = (o: { synced?: boolean; closed?: boolean; ended?: boolean } = {}) => {
    const f = new Feed({ opaques: new Opaques(async () => "", { set: () => 0, clear: () => {} }), removed: () => false });
    if (o.synced !== false) f.markSynced();
    if (o.ended) f.end("ended");
    if (o.closed) f.close();
    return f;
  };
  const transport = (o: Partial<Transport> = {}) => ({ ended: () => undefined, setup: () => true, discovering: () => true, ...o }) as Transport;
  assert.equal(usable(transport(), feed()), true);
  for (const cause of ["lost", "refused", "expired", "busy", "incompatible"] as const) assert.equal(usable(transport({ ended: () => cause }), feed()), false, cause);
  assert.equal(usable(transport({ setup: () => false }), feed()), false);
  assert.equal(usable(transport({ discovering: () => false }), feed()), false);
  assert.equal(usable(transport(), feed({ synced: false })), false);
  assert.equal(usable(transport(), feed({ ended: true })), false);
  assert.equal(usable(transport(), feed({ closed: true })), false);
});

// ---- A1d: private outputs ----

test("A1d with private outputs A alone serves E1 while B is empty, then only B serves E2; also with B refused and with B late", { timeout: 60_000 }, async () => {
  const c = cred();
  const opaque = String(await c.path("call"));
  const abs = (e: string) => Path.from(`${LABEL}/${opaque}/${e}`);
  const LOCAL = Path.from("local/cam");
  /** One generation, bound to the output of the connection it starts on. */
  const generation = async (output: Origin.Producer) => {
    const local = new Origin.Producer();
    const plain = local.route(LOCAL, { hidden: true });
    const track = plain.broadcast.createTrack("video", { timescale: Time.Timescale.MILLI });
    plain.announce();
    const g = c.produce();
    const bridge = new EncryptBridge({ local, localPath: LOCAL, relay: output, path: abs(g.epoch), generation: g, refreshMs: 50 });
    await bridge.start();
    const write = (at: number) => {
      const group = track.createGroup(BigInt(at));
      group.writeFrame({ payload: enc.encode(`frame ${at}`), timestamp: Time.Timestamp.fromMillis(at) });
      group.finish();
    };
    return { epoch: g.epoch as string, bridge, write };
  };
  /** Read a published epoch at the relay's end, which is what "serves" means. */
  const plays = async (hears: Origin.Producer, g: Awaited<ReturnType<typeof generation>>, at: number) => {
    const local = new Origin.Producer();
    const mirror = Path.from("mirror/alice");
    const d = new DecryptBridge({
      policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: LABEL, opaque }),
      credential: c,
      connect: followConnector(hears, abs),
      local,
      localPath: mirror,
    });
    d.reconcile([`${LABEL}/${opaque}/${g.epoch}`]);
    await until(() => d.trackWindow("video") !== undefined, "video admitted at the relay");
    const sub = (await follow(local, mirror))!.track("video").subscribe(SUB);
    g.write(at);
    // The newest group written before this one may be served first, from the publisher's cache.
    let got = "";
    while (got !== `frame ${at}`) [got] = (await readFrames(sub, 1)) as [string];
    await d.close();
    return got;
  };

  const connected = async () => {
    const pair = createMockTransportPair(LITE);
    const a = attempt();
    const [d, r] = await Promise.all([dial({ connect: over(pair) }, a), relay(pair)]);
    const l = line(d);
    const feed = await feedOf(l);
    await until(() => usable(l, feed), "usable");
    return { a, l, r, feed, pair, heard: listing(r.hears) };
  };
  const A = await connected();
  const e1 = await generation(A.a.output);
  await until(() => A.heard.now.has(abs(e1.epoch)), "E1 at A's relay");
  assert.equal(await plays(A.r.hears, e1, 1_000), "frame 1000");

  // B refused: it answers with a typed close after the dial resolved. A is untouched.
  {
    const pair = createMockTransportPair(LITE);
    const b = attempt();
    const l = line(await dial({ connect: over(pair) }, b));
    pair.server.close({ closeCode: SessionCode.Unauthorized, reason: SENTINEL });
    assert.equal(await l.closed, "refused");
    l.close();
    assert.ok(isClosed(b.input) && isClosed(b.output));
    assert.equal(A.l.ended(), undefined);
    assert.ok(usable(A.l, A.feed) && !isClosed(A.a.output));
    assert.deepEqual([...A.heard.now], [abs(e1.epoch)]);
  }
  // B late: the session arrives after the attempt's limit. A is untouched and B announced nothing.
  {
    const pair = createMockTransportPair(LITE);
    const b = attempt();
    let at = 0;
    const [d, r] = await Promise.all([dial({ connect: (p) => over(pair)(p).finally(() => (at = LIMIT)), now: () => at }, b), relay(pair)]);
    assert.deepEqual(d, { ok: false, cause: "lost" });
    const heard = listing(r.hears);
    await sleep(50);
    assert.deepEqual(heard.ever, []);
    assert.ok(usable(A.l, A.feed));
    assert.equal(await plays(A.r.hears, e1, 2_000), "frame 2000");
  }
  // B usable beside A: it announces nothing for as long as it is a candidate.
  const B = await connected();
  await sleep(100);
  assert.deepEqual(B.heard.ever, [], "a candidate is empty");
  assert.deepEqual([...A.heard.now], [abs(e1.epoch)]);
  assert.equal(await plays(A.r.hears, e1, 3_000), "frame 3000");
  // The swap, as §4.4 orders it: the generation ends, then the new one starts on B, then A is closed.
  const retired = e1.bridge.retire();
  A.l.close();
  const e2 = await generation(B.a.output);
  await until(() => B.heard.now.has(abs(e2.epoch)), "E2 at B's relay");
  assert.equal(await plays(B.r.hears, e2, 4_000), "frame 4000");
  await until(() => A.heard.now.size === 0, "A's relay holds nothing");
  assert.deepEqual(A.heard.ever, [abs(e1.epoch)], "A never announced E2");
  assert.deepEqual(B.heard.ever, [abs(e2.epoch)], "B never announced E1");
  assert.equal(B.l.ended(), undefined, "closing A did not touch B");
  await retired;
  await e2.bridge.retire();
  B.l.close();
});

// ---- disposal ----

test("disposal: closing a line ends its session at once, closes its input and output, and settles every connector call made on it, in that step; later calls dial nothing", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair(LITE);
  const a = attempt();
  const [d, r] = await Promise.all([dial({ connect: over(pair) }, a), relay(pair)]);
  const l = line(d);
  const connect = l.connector((e) => Path.from(`alice/x/${e}`));
  const own = new AbortController();
  const first = connect("one", own.signal);
  const second = connect("two", new AbortController().signal);
  assert.equal(await soon(Promise.race([first, second])), "pending");
  assert.equal(l.connecting, 2);
  // The reader's own abort settles its call, and no other.
  own.abort();
  assert.equal(l.connecting, 1);
  assert.equal(await soon(first), undefined);
  assert.equal(await soon(second), "pending");
  let told = 0;
  l.onChange(() => told++);
  l.close();
  assert.equal(l.connecting, 0, "in the step of the close");
  assert.equal(l.ended(), "lost", "in the step of the close");
  assert.ok(isClosed(a.input) && isClosed(a.output), "in the step of the close");
  assert.equal(l.discovering(), false);
  assert.equal(await soon(second), undefined);
  // Aborted, not drained: the relay's end hears of it well inside the second a drain may take.
  assert.notEqual(await soon(pair.server.closed, 200), "pending");
  assert.equal(await l.closed, "lost");
  assert.equal(told, 0, "a closed line tells nobody");
  l.close();
  assert.equal(asked, 0, "no session was drained");
  a.input.follow = () => assert.fail("asked of a closed line");
  assert.equal(await soon(connect("three", new AbortController().signal)), undefined);
  assert.equal(l.connecting, 0);
  assert.equal(await soon(l.announcements().next()), undefined, "the feed of a closed line is over");
  r.session.abort();
});

test("disposal: a broadcast that is there is handed over and its call no longer counted; closing the line ends it; an aborted signal asks for nothing", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair(LITE);
  const a = attempt();
  const [d, r] = await Promise.all([dial({ connect: over(pair) }, a), relay(pair)]);
  const l = line(d);
  const path = (e: string) => Path.from(`alice/x/${e}`);
  const route = r.says.route(path("one"));
  route.broadcast.createTrack("t", { timescale: null });
  const connect = l.connector(path);
  const own = new AbortController();
  const remote = await connect("one", own.signal);
  assert.ok(remote);
  assert.equal(l.connecting, 0);
  own.abort(); // the call is over: this is not a cancellation of it
  assert.equal(remote.closed.peek(), undefined, "handed over, and open");
  assert.equal(await connect("one", own.signal), undefined, "aborted before it was asked");
  // Given up at any step on the way: handed over only if the call was over by then, and otherwise
  // what the pin had found is let go of.
  const followed: ReturnType<Origin.Producer["follow"]>[] = [];
  const real = a.input.follow.bind(a.input);
  a.input.follow = (p) => (followed.push(real(p)), followed.at(-1)!);
  const outcomes = new Set<string>();
  for (let steps = 0; steps < 12; steps++) {
    const late = new AbortController();
    const call = connect("one", late.signal);
    for (let i = 0; i < steps; i++) await Promise.resolve();
    const settled: boolean = l.connecting === 0;
    late.abort();
    const got = await call;
    assert.equal(got !== undefined, settled, `after ${steps} steps`);
    outcomes.add(settled ? "handed over" : "given up");
    if (!settled) assert.notEqual(await soon(followed.at(-1)!.closed as unknown as Promise<unknown>), "pending", `after ${steps} steps: let go of`);
    got?.close();
  }
  assert.equal(outcomes.size, 2, "both happened");
  l.close();
  assert.notEqual(await soon(remote.closed as unknown as Promise<unknown>), "pending", "ended with the line");
  r.session.abort();
});

test("a session that is over before the dial resolves is a line that says so at once", { timeout: 30_000 }, async () => {
  const pair = createMockTransportPair(LITE);
  const a = attempt();
  const d = await dial({
    connect: async (p) => {
      const s = await over(pair)(p);
      pair.server.close({ closeCode: SessionCode.Expired, reason: SENTINEL });
      await s.closed;
      return s;
    },
  }, a);
  const l = line(d);
  assert.equal(l.ended(), "expired");
  assert.equal(usable(l, await feedOf(l)), false);
  assert.equal(await l.closed, "expired");
  l.close();
});

test("nothing the adapter returns holds the token, the relay's reason or an error", { timeout: 30_000 }, async () => {
  const a = attempt();
  const failed = await dial({ connect: () => Promise.reject(new NetErrors.Session(SessionCode.Unauthorized, { reason: SENTINEL })) }, a);
  assert.equal(JSON.stringify(failed), '{"ok":false,"cause":"refused"}');
  const pair = createMockTransportPair(LITE);
  const b = attempt();
  const [d] = await Promise.all([dial({ connect: over(pair) }, b), relay(pair)]);
  const l = line(d);
  pair.server.close({ closeCode: SessionCode.Unauthorized, reason: SENTINEL });
  await l.closed;
  assert.ok(!JSON.stringify(l).includes("SENTINEL"));
  assert.deepEqual(Object.keys(l), ["closed"], "no field but the promise");
  l.close();
});
