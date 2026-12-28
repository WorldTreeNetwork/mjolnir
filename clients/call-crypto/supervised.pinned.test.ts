// Reconnect r3 step S6 on the real parts: call/supervised.ts over page/dial.ts and the pinned
// @moq/net, with a real DecryptBridge as the reader. call/supervised.test.ts drives the core with
// fakes; here the questions are the ones only the real parts answer: what a loss leaves pending in
// the adapter, how a stream's failure and the close code arrive, and whether one reader plays across
// a redial and a handoff. The lite-06 wire runs over the pin's in-memory transport pair, on real
// time. No network, browser, relay process or codec, and no generation of this page's own (S7).
import "./test-writable-signal.ts"; // side-effect import (a named import would be elided)
import { test } from "node:test";
import assert from "node:assert/strict";
import { Connection, Origin, Path, SessionCode, StreamCode, Time } from "@moq/net";
import { accept } from "./node_modules/@moq/net/src/connection/index.ts";
import { createMockTransportPair } from "./node_modules/@moq/net/src/mock.ts";
import { SupervisedCore, type AdmissionSource, type CoreView } from "./call/supervised.ts";
import { dialer, type Line } from "./page/dial.ts";
import { DecryptBridge, EncryptBridge } from "./bridge.ts";
import { InstancePolicy } from "./reader-policy.ts";
import { cred, enc, follow, LABEL, readFrames, SUB, until } from "./pinned-support.ts";

type Pair = ReturnType<typeof createMockTransportPair>;
type Relay = { pair: Pair; session: Awaited<ReturnType<typeof accept>>; reset: () => void };

/** Make every request the client opens resettable by "the relay" from the test. */
function resettable(pair: Pair): () => void {
  const open = pair.client.createBidirectionalStream.bind(pair.client);
  const resets: (() => void)[] = [];
  pair.client.createBidirectionalStream = async (o) => {
    const s = await open(o);
    let ctl!: ReadableStreamDefaultController<Uint8Array>;
    const readable = new ReadableStream<Uint8Array>({ start: (c) => void (ctl = c) });
    resets.push(() => {
      try {
        ctl.error(Object.assign(new Error("reset stream"), { source: "stream", streamErrorCode: StreamCode.Internal }));
      } catch {
        // over already
      }
    });
    void (async () => {
      const r = (s.readable as ReadableStream<Uint8Array>).getReader();
      for (let x = await r.read(); !x.done; x = await r.read()) ctl.enqueue(x.value);
      ctl.close();
    })().catch(() => {});
    return { readable, writable: s.writable } as WebTransportBidirectionalStream;
  };
  return () => resets.forEach((r) => r());
}

/** A session of the core, a relay that takes every dial unless told otherwise, and a publisher there. */
async function setup(o: { nowhere?: boolean } = {}) {
  const c = cred();
  const opaque = String(await c.path("call"));
  const abs = (e: string) => Path.from(`${LABEL}/${opaque}/${e}`);
  /** What the relay announces, to every session it accepts. */
  const says = new Origin.Producer();
  const plain = new Origin.Producer();
  const at = Path.from("local/cam");
  const route = plain.route(at, { hidden: true });
  const video = route.broadcast.createTrack("video", { timescale: Time.Timescale.MILLI });
  route.announce();
  const g = c.produce();
  const publisher = new EncryptBridge({ local: plain, localPath: at, relay: says, path: abs(g.epoch), generation: g, refreshMs: 50 });
  await publisher.start();
  const write = (n: number) => {
    const group = video.createGroup(BigInt(n));
    group.writeFrame({ payload: enc.encode(`frame ${n}`), timestamp: Time.Timestamp.fromMillis(n) });
    group.finish();
  };

  const relays: Relay[] = [];
  /** How the next dials are answered; "accept" when nothing is queued. */
  const answers: ("accept" | "drop")[] = [];
  const dial = dialer({
    connect: async (props) => {
      const pair = createMockTransportPair("moq-lite-06");
      const reset = resettable(pair);
      const session = Connection.connect({ ...props, transport: pair.client });
      if (answers.shift() === "drop") pair.server.close({ closeCode: SessionCode.Internal, reason: "SENTINEL" });
      else void accept({ url: props.url, transport: pair.server, publish: says.consume(), consume: new Origin.Producer() }).then((s) => relays.push({ pair, session: s, reset }));
      return session;
    },
  });
  const lines: Line[] = [];
  const views: CoreView[] = [];
  /** Connector calls pending on each line whenever the core tells of no connection. */
  const pendingAtLoss: number[][] = [];
  const mirror = new Origin.Producer();
  const mirrorPath = Path.from("mirror/alice");
  const events: string[] = [];
  let builds = 0;
  let bridge!: DecryptBridge;
  const admission: AdmissionSource = { snapshot: () => ({ callEndsAt: null, active: null, candidate: { rev: 1, token: "a.b.c", expiresAt: 1e12 } }), onChange: () => () => {}, admitted: () => {} };
  const core = new SupervisedCore<Origin.Producer, Origin.Producer, Line>(
    { label: "me", removed: () => false, relays: ["https://relay.example:443"], admission },
    {
      timers: { set: (fn, n) => setTimeout(fn, n), clear: (h) => clearTimeout(h as any) },
      now: () => performance.now(),
      nowSec: () => Date.now() / 1000,
      jitter: () => 0.5,
      ends: () => {
        const input = new Origin.Producer();
        const output = new Origin.Producer();
        return { input, output, close: () => (input.close(), output.close()) };
      },
      dial: async (url, opt) => {
        const d = await dial(url, opt);
        if (d.ok) lines.push(d.transport);
        return d;
      },
      reader: async (_label, line) => {
        builds++;
        bridge = new DecryptBridge({
          policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: LABEL, opaque }),
          credential: c,
          // The adapter's connector as it is: nothing of ours keeps the call.
          connect: async (epoch, signal) => line()?.connector(o.nowhere ? (e) => Path.from(`nowhere/${e}`) : abs)(epoch, signal),
          local: mirror,
          localPath: mirrorPath,
          report: (e) => events.push(e.kind),
        });
        return { reconcile: (set) => bridge.reconcile(set), offline: () => bridge.offline(), release: () => bridge.close() };
      },
      opaque: async () => opaque,
    },
    (v) => {
      views.push(v);
      if (v.connection === 0) pendingAtLoss.push(lines.map((l) => l.connecting));
    },
  );
  const count = (kind: string) => events.filter((e) => e === kind).length;
  let sub: any;
  /** The one player, attached once: it reads until it has frame `n`, written until it comes. */
  const plays = async (n: number) => {
    await until(() => bridge.trackWindow("video") !== undefined, "video admitted");
    sub ??= (await follow(mirror, mirrorPath))!.track("video").subscribe(SUB);
    write(n);
    let got = "";
    while (got !== `frame ${n}`) [got] = (await readFrames(sub, 1)) as [string];
  };
  const stop = async () => {
    core.leave();
    for (const l of lines) assert.equal(l.connecting, 0);
    await publisher.retire();
  };
  return { core, views, lines, relays, answers, pendingAtLoss, count, plays, stop, builds: () => builds, get connection() { return core.view().connection; } };
}

test("SP1 the relay drops the session: the reader goes offline, the core dials again by itself, and the same reader accepts the same epoch and plays on the mirror a player already holds", { timeout: 60_000 }, async () => {
  const s = await setup();
  s.core.join();
  await until(() => s.connection === 1, "connected");
  await until(() => s.count("accepted") === 1, "accepted");
  await s.plays(1_000);
  s.relays[0]!.session.abort();
  await until(() => s.connection === 2, "connected again, with no outside call", 8_000);
  assert.equal(s.count("instance_ended"), 1);
  assert.equal(s.lines[0]!.ended(), "lost");
  await until(() => s.count("accepted") === 2, "accepted again", 8_000);
  await s.plays(2_000);
  assert.equal(s.builds(), 1);
  assert.deepEqual(s.views.map((v) => v.state).filter((x, i, a) => x !== a[i - 1]), ["connecting", "connected", "waiting", "reconnecting", "connected"]);
  await s.stop();
});

test("SP2 a connector call that is out when discovery is lost has settled when the loss step returns, though the line is still held to hear the cause", { timeout: 60_000 }, async () => {
  const s = await setup({ nowhere: true });
  s.core.join();
  await until(() => s.lines[0]?.connecting === 1, "a probe waits for its broadcast");
  s.pendingAtLoss.length = 0;
  s.relays[0]!.reset();
  await until(() => s.connection === 0, "discovery lost");
  assert.deepEqual(s.pendingAtLoss[0], [0], "in the step of the loss");
  await until(() => s.lines[0]!.ended() === "lost", "given up on");
  await s.stop();
});

test("SP3 the streams fail first and the code follows: the loss has the relay's cause and its pacing; with no code it is lost after 100 ms", { timeout: 60_000 }, async () => {
  for (const code of [SessionCode.Unauthorized, undefined]) {
    const s = await setup();
    s.core.join();
    await until(() => s.connection === 1, "connected");
    const relay = s.relays[0]!;
    relay.reset();
    await until(() => s.connection === 0, "discovery lost");
    assert.equal(s.core.view().cause, undefined, "not said yet");
    if (code !== undefined) relay.pair.server.close({ closeCode: code, reason: "SENTINEL" });
    await until(() => s.core.view().cause !== undefined, "the cause");
    const v = s.core.view();
    assert.deepEqual([v.cause, v.pacing.tier], code !== undefined ? ["refused", "slow"] : ["lost", "fast"]);
    assert.ok(!JSON.stringify(s.views).includes("SENTINEL"));
    await s.stop();
  }
});

test("SP4 a handoff: failed, the connection and its reader go on; accepted, the same reader plays from the new line and the old one is closed", { timeout: 60_000 }, async () => {
  const s = await setup();
  s.core.join();
  await until(() => s.connection === 1, "connected");
  await s.plays(1_000);
  s.answers.push("drop");
  s.core.reconnect();
  await until(() => s.core.view().kept, "failed and kept", 8_000);
  assert.equal(s.core.view().cause, "lost");
  assert.equal(s.lines[0]!.ended(), undefined);
  assert.equal(s.count("instance_ended"), 0, "the reader was not touched");
  await s.plays(2_000);
  s.core.reconnect();
  await until(() => s.connection === 3, "the replacement", 8_000);
  assert.equal(s.lines[0]!.ended(), "lost", "closed in the step of the install");
  assert.equal(s.lines.at(-1)!.ended(), undefined);
  await until(() => s.count("accepted") === 2, "accepted from the new line", 8_000);
  await s.plays(3_000);
  assert.ok(!s.views.some((v) => v.connection === 0 && v.state !== "connecting"), "never without a connection");
  await s.stop();
});
