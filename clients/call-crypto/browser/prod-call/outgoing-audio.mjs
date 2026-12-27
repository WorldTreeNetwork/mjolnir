// SPDX-License-Identifier: AGPL-3.0-or-later
// A sender whose microphone is on while its browser produces no audio: the page says so
// (mjolnir-hqdn.3). Two people, one short call, synthetic media. Acts only as a client, like
// drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node outgoing-audio.mjs <sender: brave|firefox> <viewer: brave|firefox> <out dir>
//
// What the sender's page can know is that its own encoder goes on producing frames; it has no
// evidence that anybody hears them. This driver holds that one stage still, as the review of the
// second repair did: after a healthy start, every AudioEncoder of the sender's page goes on
// taking input and gives no output.
//
// Part 1, healthy, 8 s: the line says "Microphone live.", the button "Microphone: live", the
// viewer decodes audio, and "not sending" is never said.
// Part 2, output withheld, 12 s: the viewer decodes no more audio. Expected of the sender's page:
// for the first four seconds nothing changes; by the eighth the line says the microphone is on
// and this browser is not sending any sound, the button says "on, not sending", and neither says
// "live" again while it lasts.
// Part 3, the sender does what the line says, with the encoder left alone again: microphone off,
// then on. Expected: "Microphone live." again and the viewer decodes and hears audio.
// Never, in any part: the camera's line changes, or the page leaves "connected".
import { OBSERVE, sampleInPage } from "./observe.mjs";
import { attr, run, sleep, until } from "./lib.mjs";

const [senderKind, viewerKind, outDir] = process.argv.slice(2);
if (!outDir) throw new Error("usage: outgoing-audio.mjs <sender> <viewer> <out dir>");

// Every AudioEncoder the page makes: how many, how many chunks they gave, and how many were held
// back while `withhold` was set.
const INJECT = `(() => {
  const N = globalThis.AudioEncoder;
  if (!N) return;
  const F = (globalThis[Symbol.for("mjolnir.outgoing-audio")] = { made: 0, outputs: 0, withheld: 0, withhold: false });
  globalThis.AudioEncoder = new Proxy(N, { construct(t, args, nt) {
    const init = args[0];
    F.made++;
    return Reflect.construct(t, [{ output: (...a) => { if (F.withhold) { F.withheld++; return; } F.outputs++; return init.output(...a); }, error: (e) => init.error(e) }], nt);
  } });
})();`;

/** The sender's microphone line and button, its camera line, and the encoder counters. */
const lookSender = (page) =>
  page.evaluate(() => {
    const F = globalThis[Symbol.for("mjolnir.outgoing-audio")];
    const line = document.querySelector("#audio-state");
    const button = document.querySelector("#toggle-mic");
    return {
      line: line?.textContent ?? null,
      code: line?.dataset.code ?? null,
      phase: line?.dataset.phase ?? null,
      outgoing: line?.dataset.outgoing ?? null,
      button: button?.textContent ?? null,
      camera: document.querySelector("#video-state")?.textContent ?? null,
      state: document.querySelector("#app")?.dataset.state ?? null,
      encoders: F?.made ?? null,
      encoded: F?.outputs ?? null,
      withheld: F?.withheld ?? null,
    };
  });
const lookViewer = (page) =>
  page.evaluate(() => {
    const rec = globalThis[Symbol.for("mjolnir.prodcall")];
    return { audioOut: rec.decoders.AudioDecoder?.outputs ?? 0, state: document.querySelector("#app")?.dataset.state ?? null };
  });
const withhold = (page, on) => page.evaluate((v) => void (globalThis[Symbol.for("mjolnir.outgoing-audio")].withhold = v), on);
const loud = async (page) => (await page.evaluate(sampleInPage)).audio.reduce((n, a) => n + a.loudWindows, 0);

/** Both pages, every 250 ms, for `ms`. */
async function series(sender, viewer, ms) {
  const t0 = Date.now();
  const out = [];
  while (Date.now() - t0 < ms) {
    const [s, v] = await Promise.all([lookSender(sender), lookViewer(viewer)]);
    out.push({ ms: Date.now() - t0, ...s, viewerDecoded: v.audioOut, viewerState: v.state });
    await sleep(250);
  }
  return out;
}
const uniq = (a) => [...new Set(a)];
const NOT_SENDING = "Microphone on, but this browser is not sending any sound. Switch it off and on again.";
const says = (x) => ({ line: x.line, button: x.button });
const saysLive = (x) => /\blive\b/i.test(x.line ?? "") || /\blive\b/i.test(x.button ?? "");

const r = await run("outgoing-audio", outDir, { sender: senderKind, viewer: viewerKind });
const { checks, step } = r;
try {
  const sender = await r.open("sender", senderKind, [OBSERVE, INJECT]);
  const link = await r.ownerReady(sender);
  await sender.click("#join");
  await until(() => attr(sender, "#app", "data-state"), (s) => s === "connected", 30000);
  const viewer = await r.open("viewer", viewerKind, [OBSERVE]);
  if ((await r.guestJoin(viewer, link)) !== "connected") throw new Error("the viewer did not connect");
  await until(() => lookViewer(viewer), (x) => x.audioOut > 50, 30000, 200);
  await until(() => lookSender(sender), (x) => x.line === "Microphone live." && (x.outgoing === "flowing" || x.outgoing === null), 15000, 200);
  await viewer.evaluate(sampleInPage); // audio windows restart here

  // ---- part 1: healthy ----
  const one = await series(sender, viewer, 8000);
  const heard1 = await loud(viewer);
  const camera = one[0].camera;
  step("healthy, 8 s", {
    says: uniq(one.map((x) => JSON.stringify(says(x)))).map((x) => JSON.parse(x)),
    outgoing: uniq(one.map((x) => x.outgoing)),
    senderEncoded: one.at(-1).encoded - one[0].encoded,
    viewerDecoded: one.at(-1).viewerDecoded - one[0].viewerDecoded,
    viewerLoudWindows: heard1,
  });
  checks.liveAndHeardWhileHealthy = one.every((x) => x.line === "Microphone live." && x.button === "Microphone: live") && one.at(-1).viewerDecoded - one[0].viewerDecoded > 200 && heard1 > 0;
  // A page without the change has no such attribute at all: this check is the change's own.
  checks.saidToBeFlowing = one.every((x) => x.outgoing === "flowing");

  // ---- part 2: the encoder gives no output ----
  await withhold(sender, true);
  const two = await series(sender, viewer, 12000);
  const firstNot = two.find((x) => x.line === NOT_SENDING);
  const after = firstNot ? two.slice(two.indexOf(firstNot)) : [];
  // What was already on its way arrives in the first second; after that, nothing.
  const lateDecoded = two.at(-1).viewerDecoded - (two.find((x) => x.ms >= 1500) ?? two.at(-1)).viewerDecoded;
  step("encoder output withheld, 12 s", {
    says: uniq(two.map((x) => JSON.stringify(says(x)))).map((x) => JSON.parse(x)),
    outgoing: uniq(two.map((x) => x.outgoing)),
    notSendingAfterMs: firstNot?.ms ?? null,
    senderWithheld: two.at(-1).withheld,
    senderEncoded: two.at(-1).encoded - two[0].encoded,
    viewerDecodedAfter1500ms: lateDecoded,
    states: uniq(two.map((x) => x.state)),
  });
  checks.viewerGotNoAudioWhileWithheld = two.at(-1).withheld > 200 && lateDecoded === 0;
  checks.nothingSaidForFourSeconds = two.filter((x) => x.ms < 4000).every((x) => x.line === "Microphone live.");
  checks.saidNotSendingWithinEightSeconds = firstNot !== undefined && firstNot.ms <= 8000;
  checks.buttonSaidNotSending = after.length > 0 && after.every((x) => x.button === "Microphone: on, not sending");
  checks.neverLiveAgainWhileWithheld = after.length > 0 && after.every((x) => !saysLive(x) && x.outgoing === "stalled");
  // The choice and the catalog did not move: it is the same microphone, still announced.
  checks.stillOnAndAnnounced = two.every((x) => x.phase === "live" && x.code === "audio_live" && x.encoders === two[0].encoders);

  // ---- part 3: off and on, the encoder left alone ----
  await withhold(sender, false);
  const base3 = await lookViewer(viewer);
  await viewer.evaluate(sampleInPage);
  await sender.click("#toggle-mic");
  await until(() => lookSender(sender), (x) => x.phase === "off", 10000, 100);
  const t3 = Date.now();
  await sender.click("#toggle-mic");
  const liveAgain = await until(() => lookSender(sender), (x) => x.line === "Microphone live." && x.outgoing === "flowing", 20000, 100);
  const liveAfterMs = Date.now() - t3;
  const heardAgain = await until(() => lookViewer(viewer), (x) => x.audioOut - base3.audioOut > 100, 20000, 200);
  await sleep(1500);
  const heard3 = await loud(viewer);
  step("microphone off and on again", { ...says(liveAgain), outgoing: liveAgain.outgoing, liveAfterMs, encoders: liveAgain.encoders, viewerDecoded: heardAgain.audioOut - base3.audioOut, viewerLoudWindows: heard3 });
  checks.offAndOnBroughtItBack = liveAgain.line === "Microphone live." && liveAgain.button === "Microphone: live" && liveAgain.outgoing === "flowing" && heardAgain.audioOut - base3.audioOut > 100 && heard3 > 0;

  const all = [...one, ...two];
  checks.cameraLineNeverMoved = all.every((x) => x.camera === camera) && (await lookSender(sender)).camera === camera;
  checks.connectedThroughout = all.every((x) => x.state === "connected" && x.viewerState === "connected");
  r.out.series = { healthy: one, withheld: two };

  await viewer.click("#leave").catch(() => {});
  await sender.click("#leave").catch(() => {});
} catch (e) {
  r.fail(e);
} finally {
  await r.close();
}
process.exit(r.finish(`outgoing-audio-${senderKind}-sender.json`) ? 0 : 1);
