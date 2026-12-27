// SPDX-License-Identifier: AGPL-3.0-or-later
// "Video playing." ends the moment the picture is gone (review 2026-12-27 of the repair, P1
// "Playing survives a cleared picture"). Two people, one short call, synthetic media. Acts only as
// a client, like drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node playback.mjs <viewer: brave|firefox> <sender: brave|firefox> <out dir>
//
// After the viewer has seen the sender's video playing, the viewer's VideoDecoder reports an error
// (as the browser would) and every later picture is kept from the page. The pinned player clears
// the tile to black. The driver reads the canvas and the page's line in one step, every 100 ms.
// Expected: no step in which the canvas is entirely black and the line says "Video playing.".
// Then pictures are let through again. The pinned decoder keeps a failure for its source (same
// broadcast instance, track and configuration), and the page's player reads a mirror that outlives
// a connection. Since mjolnir-hqdn.2 the page builds that person's video again itself, so the
// video is expected back with nothing pressed (decoder-retry.mjs is the driver for that). This
// driver records what brought it back and requires only that "playing" never returns without
// newly painted pictures.
import { OBSERVE } from "./observe.mjs";
import { attr, run, sleep, until } from "./lib.mjs";

const [viewerKind, senderKind, outDir] = process.argv.slice(2);
if (!outDir) throw new Error("usage: playback.mjs <viewer> <sender> <out dir>");
const BLACK_SECONDS = Number(process.env.BLACK_SECONDS ?? 6);

// Every VideoDecoder the page makes. fail(): each reports an error once; from then on decoded
// pictures are closed instead of handed on, until heal().
const DECODE = `(() => {
  const N = VideoDecoder;
  const F = (globalThis[Symbol.for("mjolnir.decode")] = { failing: false, inits: [], kept: 0,
    fail() { this.failing = true; for (const i of this.inits.splice(0)) { try { i.error(new DOMException("injected by the test", "EncodingError")); } catch {} } },
    heal() { this.failing = false; } });
  globalThis.VideoDecoder = new Proxy(N, { construct(t, args, nt) {
    const init = args[0];
    F.inits.push(init);
    return Reflect.construct(t, [{ output: (f) => { if (F.failing) { F.kept++; f.close(); return; } init.output(f); }, error: (e) => init.error(e) }], nt);
  } });
})();`;

/** The line and the canvas, read in the same step. */
const look = (page) =>
  page.evaluate(() => {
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
    return { says: line?.dataset.video ?? null, caption: document.querySelector("#stage figcaption")?.textContent ?? null, paints: Number(row?.dataset.paints ?? NaN), frames: Number(row?.dataset.frames ?? NaN), black, kept: globalThis[Symbol.for("mjolnir.decode")]?.kept ?? null };
  });

const r = await run("playback", outDir, { viewer: viewerKind, sender: senderKind });
const { checks, step } = r;
try {
  const sender = await r.open("sender", senderKind, [OBSERVE]);
  const link = await r.ownerReady(sender);
  await sender.click("#join");
  await until(() => attr(sender, "#app", "data-state"), (s) => s === "connected", 30000);
  const viewer = await r.open("viewer", viewerKind, [OBSERVE, DECODE]);
  if ((await r.guestJoin(viewer, link)) !== "connected") throw new Error("the viewer did not connect");
  const playing = await until(() => look(viewer), (x) => x.says === "peer_video_playing" && x.paints >= 6 && x.black === false, 30000, 200);
  step("viewer: playing before the failure", playing);
  checks.playingBeforeTheFailure = playing.says === "peer_video_playing" && playing.black === false;

  await viewer.evaluate(() => globalThis[Symbol.for("mjolnir.decode")].fail());
  const failedAt = Date.now();
  const series = [];
  while (Date.now() - failedAt < BLACK_SECONDS * 1000) {
    series.push({ ms: Date.now() - failedAt, ...(await look(viewer)) });
    await sleep(100);
  }
  const blackAndPlaying = series.filter((x) => x.black === true && x.says === "peer_video_playing");
  const firstBlack = series.find((x) => x.black === true);
  step(`viewer: ${BLACK_SECONDS} s after the decoder error`, {
    samples: series.length,
    blackSamples: series.filter((x) => x.black === true).length,
    blackAndSaysPlaying: blackAndPlaying.length,
    firstBlackMs: firstBlack?.ms ?? null,
    lastBlackAndPlayingMs: blackAndPlaying.at(-1)?.ms ?? null,
    says: [...new Set(series.map((x) => x.says))],
    captions: [...new Set(series.filter((x) => x.black).map((x) => (x.caption ?? "").replace(/^[^—]*/, "")))],
    picturesKeptBack: series.at(-1).kept,
  });
  // The test proves nothing unless the tile really went black.
  checks.tileWentBlack = series.filter((x) => x.black === true).length >= 10;
  checks.neverPlayingOverABlackTile = blackAndPlaying.length === 0;
  checks.captionNeverBareOverABlackTile = series.filter((x) => x.black).every((x) => (x.caption ?? "").includes(" — "));

  // The pinned decoder keeps a failure for its source until another source is selected: letting
  // pictures through again does not bring the video back by itself. What does is recorded, not
  // required; what is required is that "playing" comes back only with newly painted pictures.
  await viewer.evaluate(() => globalThis[Symbol.for("mjolnir.decode")].heal());
  const paints0 = series.at(-1).paints;
  const after = [];
  const watch = async (ms) => {
    const x = await until(async () => (after.push(await look(viewer)), after.at(-1)), (x) => x.says === "peer_video_playing", ms, 200);
    return x.says === "peer_video_playing";
  };
  let recoveredBy = (await watch(6000)) ? "nothing: it came back by itself" : undefined;
  if (!recoveredBy) {
    await sender.click("#toggle-camera");
    await sleep(1500);
    await sender.click("#toggle-camera");
    if (await watch(15000)) recoveredBy = "the sender switching the camera off and on";
  }
  if (!recoveredBy) {
    await viewer.click("#reconnect");
    if (await watch(15000)) recoveredBy = "the viewer pressing Reconnect";
  }
  const last = after.at(-1);
  step("viewer: after pictures are let through again", { recoveredBy: recoveredBy ?? "neither the sender's camera off and on nor the viewer's Reconnect", says: [...new Set(after.map((x) => x.says))], newPaints: last.paints - paints0, black: last.black });
  r.out.observed = { recoveredBy: recoveredBy ?? null };
  checks.playingOnlyWithNewPaintedPictures = after.every((x) => x.says !== "peer_video_playing" || (x.paints > paints0 && x.black === false));
  r.out.series = series;
  await viewer.click("#leave").catch(() => {});
  await sender.click("#leave").catch(() => {});
} catch (e) {
  r.fail(e);
} finally {
  await r.close();
}
process.exit(r.finish(`playback-${viewerKind}-viewer.json`) ? 0 : 1);
