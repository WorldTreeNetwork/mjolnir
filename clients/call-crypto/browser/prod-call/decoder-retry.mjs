// SPDX-License-Identifier: AGPL-3.0-or-later
// A viewer's video decoder fails for one person: the page builds that person's video again, their
// sound goes on, and nothing else in the call moves (mjolnir-hqdn.2). Two people, one short call,
// synthetic media. Acts only as a client, like drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node decoder-retry.mjs <viewer: brave|firefox> <sender: brave|firefox> <out dir>
//
// Part 1, one failure. After the viewer has seen and heard the sender, every VideoDecoder the
// viewer's page has reports an error once, as the browser would. Expected, with no press by
// anyone: the line says the video stopped and is being tried again; one new VideoDecoder is made;
// "Video playing." returns with newly painted pictures; and through all of it the viewer's audio
// decoder is the same one, goes on producing sound in every second, and the connection is the
// same connection.
//
// Part 2, a failure every time. From now on each VideoDecoder reports an error 300 ms after it is
// made. The page tries three times in a round (after 1 s, 5 s and 15 s) and part 1 was the first,
// so expected: two more are made, about 5 s and 20 s in, and then no more; the line says it
// cannot be shown and names Reconnect; the sound goes on. Then decoders are left alone again and
// the viewer presses Reconnect: one more is made and the video plays.
// Never, in either part: "not on screen" said of a tile that is on screen.
import { OBSERVE, sampleInPage } from "./observe.mjs";
import { attr, run, sleep, until } from "./lib.mjs";

const [viewerKind, senderKind, outDir] = process.argv.slice(2);
if (!outDir) throw new Error("usage: decoder-retry.mjs <viewer> <sender> <out dir>");

// Every VideoDecoder the page makes, over the observation wrap. failAll(): each one that has not
// reported yet reports an error now. eachAfterMs: each new one reports its error that long after
// it is made, until it is set to null again.
const INJECT = `(() => {
  const N = VideoDecoder;
  const F = (globalThis[Symbol.for("mjolnir.decoder-retry")] = { live: [], eachAfterMs: null,
    failAll() { for (const d of this.live.splice(0)) d(); } });
  globalThis.VideoDecoder = new Proxy(N, { construct(t, args, nt) {
    const init = args[0];
    let reported = false;
    const report = () => { if (reported) return; reported = true; try { init.error(new DOMException("injected by the test", "EncodingError")); } catch {} };
    F.live.push(report);
    if (F.eachAfterMs !== null) setTimeout(report, F.eachAfterMs);
    return Reflect.construct(t, [init], nt);
  } });
})();`;

/** The line, the caption, the canvas and the counters, read in one step. */
const look = (page) =>
  page.evaluate(() => {
    const rec = globalThis[Symbol.for("mjolnir.prodcall")];
    const line = document.querySelector("#peer-states li");
    const row = document.querySelector("#peers li");
    const c = document.querySelector("#stage canvas");
    let black = null;
    if (c && c.width && c.height) {
      const small = (c.__small ??= Object.assign(document.createElement("canvas"), { width: 32, height: 32 }));
      const g = small.getContext("2d", { willReadFrequently: true });
      g.drawImage(c, 0, 0, 32, 32);
      const px = g.getImageData(0, 0, 32, 32).data;
      let max = 0;
      for (let i = 0; i < px.length; i += 4) max = Math.max(max, px[i], px[i + 1], px[i + 2]);
      black = max < 8;
    }
    return {
      says: line?.dataset.video ?? null,
      caption: (document.querySelector("#stage figcaption")?.textContent ?? "").replace(/^[^—]*/, ""),
      paints: Number(row?.dataset.paints ?? NaN),
      black,
      state: document.querySelector("#app")?.dataset.state ?? null,
      videoDecoders: rec.decoders.VideoDecoder?.made ?? 0,
      videoErrors: rec.decoders.VideoDecoder?.errors.length ?? 0,
      audioDecoders: rec.decoders.AudioDecoder?.made ?? 0,
      audioOut: rec.decoders.AudioDecoder?.outputs ?? 0,
      transports: rec.transports.length,
    };
  });
const failAll = (page) => page.evaluate(() => globalThis[Symbol.for("mjolnir.decoder-retry")].failAll());
const each = (page, ms) => page.evaluate((v) => void (globalThis[Symbol.for("mjolnir.decoder-retry")].eachAfterMs = v), ms);

/** Sample every 100 ms until `done` or `ms` passed. */
async function series(page, t0, ms, done = () => false) {
  const out = [];
  while (Date.now() - t0 < ms) {
    const x = { ms: Date.now() - t0, ...(await look(page)) };
    out.push(x);
    if (done(x, out)) break;
    await sleep(100);
  }
  return out;
}
/** The fewest audio frames decoded in any full second of the series. */
function leastAudioPerSecond(s) {
  let least = Infinity;
  for (let i = 0; i < s.length; i++) {
    const j = s.findIndex((x) => x.ms >= s[i].ms + 1000);
    if (j < 0) break;
    least = Math.min(least, s[j].audioOut - s[i].audioOut);
  }
  return Number.isFinite(least) ? least : null;
}
const uniq = (a) => [...new Set(a)];

const r = await run("decoder-retry", outDir, { viewer: viewerKind, sender: senderKind });
const { checks, step } = r;
try {
  const sender = await r.open("sender", senderKind, [OBSERVE]);
  const link = await r.ownerReady(sender);
  await sender.click("#join");
  await until(() => attr(sender, "#app", "data-state"), (s) => s === "connected", 30000);
  const viewer = await r.open("viewer", viewerKind, [OBSERVE, INJECT]);
  if ((await r.guestJoin(viewer, link)) !== "connected") throw new Error("the viewer did not connect");
  const playing = await until(() => look(viewer), (x) => x.says === "peer_video_playing" && x.paints >= 6 && x.black === false && x.audioOut > 50, 30000, 200);
  await viewer.evaluate(sampleInPage); // audio windows restart here
  await sleep(1500);
  const heardBefore = (await viewer.evaluate(sampleInPage)).audio.reduce((n, a) => n + a.loudWindows, 0);
  step("viewer: playing and heard before the failure", { ...playing, loudWindowsIn1500ms: heardBefore });
  checks.playingAndHeardBefore = playing.says === "peer_video_playing" && heardBefore > 0;

  // ---- part 1: one failure ----
  const before = await look(viewer);
  await failAll(viewer);
  const t1 = Date.now();
  const one = await series(viewer, t1, 20000, (x, all) => x.says === "peer_video_playing" && x.paints > before.paints && all.some((y) => y.says !== "peer_video_playing"));
  const back = one.at(-1);
  const heardDuring = (await viewer.evaluate(sampleInPage)).audio.reduce((n, a) => n + a.loudWindows, 0);
  step("viewer: one decoder failure, nothing pressed", {
    says: uniq(one.map((x) => x.says)),
    captions: uniq(one.map((x) => x.caption)),
    backAfterMs: back.says === "peer_video_playing" ? back.ms : null,
    newPaints: back.paints - before.paints,
    videoDecodersMade: back.videoDecoders - before.videoDecoders,
    audioDecodersMade: back.audioDecoders - before.audioDecoders,
    audioFramesDecoded: back.audioOut - before.audioOut,
    leastAudioFramesInASecond: leastAudioPerSecond(one),
    loudWindows: heardDuring,
    transports: [before.transports, back.transports],
    states: uniq(one.map((x) => x.state)),
  });
  checks.saidItIsTryingAgain = one.some((x) => x.says === "peer_video_retrying" && x.caption.includes("Trying again"));
  checks.videoCameBackWithNothingPressed = back.says === "peer_video_playing" && back.paints > before.paints && back.black === false;
  checks.neverPlayingOverABlackTile = one.every((x) => !(x.black === true && x.says === "peer_video_playing"));
  checks.oneNewVideoDecoder = back.videoDecoders - before.videoDecoders === 1;
  checks.theAudioDecoderIsTheSameOne = back.audioDecoders === before.audioDecoders;
  checks.soundInEverySecond = (leastAudioPerSecond(one) ?? 0) > 0 && heardDuring > 0;
  checks.sameConnection = back.transports === before.transports && one.every((x) => x.state === "connected");

  // ---- part 2: a failure every time ----
  await sleep(1000);
  const start2 = await look(viewer);
  await each(viewer, 300);
  await failAll(viewer);
  const t2 = Date.now();
  const many = await series(viewer, t2, 45000, (x) => x.says === "peer_video_gave_up");
  const gaveUp = many.at(-1);
  // Given up: nothing more is made for as long as we look.
  const rest = await series(viewer, Date.now(), 8000);
  const made = (many.concat(rest).at(-1).videoDecoders ?? 0) - start2.videoDecoders;
  const madeAt = [];
  for (let i = 1; i < many.length; i++) if (many[i].videoDecoders > many[i - 1].videoDecoders) madeAt.push(many[i].ms);
  step("viewer: every decoder fails 300 ms after it is made", {
    says: uniq(many.map((x) => x.says)),
    gaveUpAfterMs: gaveUp.says === "peer_video_gave_up" ? gaveUp.ms : null,
    caption: gaveUp.caption,
    videoDecodersMade: made,
    madeAtMs: madeAt,
    madeWhileGivenUp: rest.at(-1).videoDecoders - gaveUp.videoDecoders,
    saysWhileGivenUp: uniq(rest.map((x) => x.says)),
    audioDecodersMade: rest.at(-1).audioDecoders - start2.audioDecoders,
    leastAudioFramesInASecond: leastAudioPerSecond(many.concat(rest.map((x) => ({ ...x, ms: x.ms + gaveUp.ms })))),
  });
  // Three tries in a round: the one of part 1, and these two.
  checks.gaveUpAfterThreeTriesInAll = gaveUp.says === "peer_video_gave_up" && made === 2 && back.videoDecoders - before.videoDecoders === 1;
  checks.secondAndThirdTryAfter5sAnd15s = madeAt.length === 2 && madeAt[0] >= 4800 && madeAt[0] <= 6500 && madeAt[1] - madeAt[0] >= 15000 && madeAt[1] - madeAt[0] <= 17000;
  checks.saidPressReconnect = gaveUp.caption.includes("Press Reconnect");
  checks.nothingMadeWhileGivenUp = rest.at(-1).videoDecoders === gaveUp.videoDecoders && rest.every((x) => x.says === "peer_video_gave_up");
  checks.neverPlayingWhileFailing = many.concat(rest).every((x) => x.says !== "peer_video_playing" || x.ms < 400);
  checks.soundWhileTheVideoFailed = (leastAudioPerSecond(rest) ?? 0) > 0 && rest.at(-1).audioDecoders === start2.audioDecoders;

  await each(viewer, null);
  const before3 = await look(viewer);
  await viewer.click("#reconnect");
  const t3 = Date.now();
  const again = await series(viewer, t3, 30000, (x) => x.says === "peer_video_playing" && x.paints > before3.paints);
  const end = again.at(-1);
  step("viewer: decoders left alone again, Reconnect pressed", {
    says: uniq(again.map((x) => x.says)),
    backAfterMs: end.says === "peer_video_playing" ? end.ms : null,
    newPaints: end.paints - before3.paints,
    videoDecodersMade: end.videoDecoders - before3.videoDecoders,
    audioDecodersMade: end.audioDecoders - before3.audioDecoders,
    transports: [before3.transports, end.transports],
  });
  checks.reconnectBroughtTheVideoBack = end.says === "peer_video_playing" && end.paints > before3.paints && end.black === false;

  checks.neverSaidNotOnScreen = [...one, ...many, ...rest, ...again].every((x) => x.says !== "peer_video_paused");
  r.out.series = { one, many, rest, again };
  await viewer.click("#leave").catch(() => {});
  await sender.click("#leave").catch(() => {});
} catch (e) {
  r.fail(e);
} finally {
  await r.close();
}
process.exit(r.finish(`decoder-retry-${viewerKind}-viewer.json`) ? 0 : 1);
