// SPDX-License-Identifier: AGPL-3.0-or-later
// What the page says about the camera and the microphone is true at every moment (bead
// mjolnir-hqdn.5; review 2026-12-27 of repair 2, P0). Two people, one short call, synthetic media.
// Acts only as a client, like drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node device-state.mjs <owner: brave|firefox> <guest: brave|firefox> <case> <out dir>
//
// The owner's page is sampled every 50 ms from before Join is pressed: the words of each device's
// line, the words and pressed state of its button, how many tracks of that kind the page holds live,
// and how many requests for it are outstanding. Every press of a button is recorded with its time.
//
//   case  worklet     the microphone's capture worklet is held back for HOLD_MS after the page has
//                     the microphone (the review's steps); then let through. Nothing is pressed
//                     after Join. Audio must arrive at the guest.
//         failed      the owner's first WebTransport session is refused; nothing but Reconnect is
//                     pressed. Audio and video must arrive at the guest.
//         off-during  as `worklet`, and the owner switches the microphone off during the hold. No
//                     audio may ever arrive; then it is switched on, and audio arrives.
//         late-grant  the browser's answers to both device requests are held; the owner switches
//                     both off while they are outstanding; then the answers are let through. The
//                     late tracks must be stopped at once and nothing may arrive.
//
// The rule checked on every sample, for each device: the page does not read "off" (or "muted")
// while a track of the device is live or a request for it is outstanding; and it does not read
// "off" at any time before media of that device arrives at the guest unless the device's own
// button was pressed in between. "Live" is not said before anything of it has arrived. Every case
// ends with Leave: from that press on, no device line or button is on the page and no track is held.
import { OBSERVE, sampleInPage } from "./observe.mjs";
import { attr, DEVICES, DIAL, run, sleep, until } from "./lib.mjs";

const [ownerKind, guestKind, mode, outDir] = process.argv.slice(2);
if (!["worklet", "failed", "off-during", "late-grant"].includes(mode) || !outDir) throw new Error("usage: device-state.mjs <owner> <guest> <worklet|failed|off-during|late-grant> <out dir>");
const HOLD_MS = Number(process.env.HOLD_MS ?? 4500);
const QUIET_MS = Number(process.env.QUIET_MS ?? 8000);

/**
 * In the owner's page, before any page script: hold the capture worklet or the device grants until
 * release(), count outstanding device requests, record presses, and sample what is shown.
 */
const WATCH = (holdWorklet, holdGrant) => `(() => {
  let openW, openG;
  const gateW = ${holdWorklet} ? new Promise((r) => (openW = r)) : Promise.resolve();
  const gateG = ${holdGrant} ? new Promise((r) => (openG = r)) : Promise.resolve();
  const W = (globalThis[Symbol.for("mjolnir.watch")] = { samples: [], after: [], presses: [], pending: { video: 0, audio: 0 }, worklets: 0,
    releaseWorklet() { openW?.(); }, releaseGrants() { openG?.(); } });
  if (globalThis.AudioWorklet) {
    const add = AudioWorklet.prototype.addModule;
    AudioWorklet.prototype.addModule = async function (...a) { W.worklets++; await gateW; return add.apply(this, a); };
  }
  const md = navigator.mediaDevices;
  if (md) {
    const gum = md.getUserMedia.bind(md);
    md.getUserMedia = async (c) => {
      const k = c && c.audio ? "audio" : "video";
      W.pending[k]++;
      try { await gateG; return await gum(c); } finally { W.pending[k]--; }
    };
  }
  document.addEventListener("click", (e) => { const id = e.target && e.target.id; if (id) W.presses.push({ t: Date.now(), id }); }, true);
  const read = (line, button) => {
    const l = document.querySelector(line), b = document.querySelector(button);
    return l && b ? { text: l.textContent, code: l.dataset.code ?? "", phase: l.dataset.phase ?? "", pressed: b.getAttribute("aria-pressed"), button: b.textContent, buttonPhase: b.dataset.phase ?? "" } : null;
  };
  const words = (q) => document.querySelector(q)?.textContent ?? null;
  setInterval(() => {
    const v = globalThis[Symbol.for("mjolnir.devices")];
    // After Leave is pressed: whatever is still on the page about a device, and what is still held.
    if (W.presses.some((p) => p.id === "leave")) {
      if (W.after.length < 200) W.after.push({ t: Date.now(), state: document.querySelector("#app")?.dataset.state ?? "", lines: [words("#audio-state"), words("#video-state"), words("#screen-state")], buttons: [words("#toggle-mic"), words("#toggle-camera"), words("#toggle-screen")], live: v ? v.live() : { video: 0, audio: 0 } });
      return;
    }
    const mic = read("#audio-state", "#toggle-mic"), cam = read("#video-state", "#toggle-camera");
    if (!mic || !cam || W.samples.length > 6000) return;
    W.samples.push({ t: Date.now(), state: document.querySelector("#app")?.dataset.state ?? "", mic, cam, live: v ? v.live() : { video: 0, audio: 0 }, pending: { ...W.pending } });
  }, 50);
})();`;

const r = await run("device-state", outDir, { case: mode, owner: ownerKind, guest: guestKind });
const { checks, step } = r;
const guestGot = async (page) => {
  const s = await page.evaluate(sampleInPage);
  return {
    videoFrames: s.peers.reduce((n, p) => n + (p.frames || 0), 0),
    paints: s.peers.reduce((n, p) => n + (p.paints || 0), 0),
    audioDecoded: s.decoders.AudioDecoder?.outputs ?? 0,
    loud: s.audio.reduce((n, a) => n + a.loudWindows, 0),
  };
};
const watch = (page) => page.evaluate(() => globalThis[Symbol.for("mjolnir.watch")]);
const last = async (page) => (await watch(page)).samples.at(-1);
/** The words a person would read as "this device is off". "Switching off…" is not that. */
const readsOff = (words) => /\b(off|muted)\b/i.test(words ?? "") && !/switching off|stopping/i.test(words ?? "");
const says = (x) => `${x.text} [${x.button}]`;

try {
  const owner = await r.open("owner", ownerKind, [OBSERVE, DIAL(mode === "failed" ? 1 : 0, false), DEVICES, WATCH(mode === "worklet" || mode === "off-during", mode === "late-grant")]);
  const link = await r.ownerReady(owner);
  // What the Join screen says before anything is on.
  const notice = await owner.locator("#join-notice").first().textContent({ timeout: 500 }).catch(() => null);
  step("owner: the Join screen says", { notice });
  checks.joinScreenSaysBothTurnOn = /camera/i.test(notice ?? "") && /microphone/i.test(notice ?? "") && /\bon\b/i.test(notice ?? "");
  const guest = await r.open("guest", guestKind, [OBSERVE]);
  if ((await r.guestJoin(guest, link)) !== "connected") throw new Error("the guest did not connect");
  await guestGot(guest);

  const pressedJoinAt = Date.now();
  await owner.click("#join");
  /** Audio (and video) of the owner at the guest, polled; the time each first arrived. */
  const arrived = { audio: undefined, video: undefined, audioFrames: 0, loud: 0, paints: 0 };
  const poll = async () => {
    const g = await guestGot(guest);
    arrived.audioFrames = g.audioDecoded;
    arrived.loud += g.loud;
    arrived.paints = g.paints;
    if (arrived.audio === undefined && g.audioDecoded > 0) arrived.audio = Date.now();
    if (arrived.video === undefined && g.paints > 0) arrived.video = Date.now();
    return arrived;
  };
  let releasedAt;
  let quietUntil;

  if (mode === "failed") {
    await until(() => attr(owner, "#status", "data-code"), (c) => c === "reconnect_failed", 30000);
    await sleep(3000);
    step("owner: the first join failed; three seconds later", await last(owner));
    await owner.click("#reconnect");
  } else if (mode === "late-grant") {
    await until(() => watch(owner).then((w) => w.pending), (p) => p.audio > 0 && p.video > 0, 30000, 50);
    await sleep(500);
    step("owner: both device requests are outstanding", await last(owner));
    await owner.click("#toggle-camera");
    await owner.click("#toggle-mic");
    await sleep(1000);
    step("owner: both switched off while the requests are outstanding", await last(owner));
    releasedAt = Date.now();
    await owner.evaluate(() => globalThis[Symbol.for("mjolnir.watch")].releaseGrants());
    await sleep(500);
    step("owner: half a second after the browser answered", await last(owner));
    quietUntil = Date.now() + QUIET_MS;
  } else {
    // The page has the microphone, and its worklet has not loaded.
    await until(() => last(owner), (s) => s && s.live.audio > 0 && s.state === "connected", 30000, 50);
    await sleep(1000);
    step("owner: one second into the hold", await last(owner));
    if (mode === "off-during") {
      await owner.click("#toggle-mic");
      await sleep(500);
      step("owner: microphone switched off during the hold", await last(owner));
    }
    await sleep(HOLD_MS - 1000);
    await poll();
    step(`owner: ${HOLD_MS} ms into the hold`, { ...(await last(owner)), guestAudioFramesSoFar: arrived.audioFrames });
    checks.nothingHeardDuringTheHold = arrived.audioFrames === 0;
    releasedAt = Date.now();
    await owner.evaluate(() => globalThis[Symbol.for("mjolnir.watch")].releaseWorklet());
    if (mode === "off-during") quietUntil = Date.now() + QUIET_MS;
  }

  if (quietUntil) {
    while (Date.now() < quietUntil) {
      await poll();
      await sleep(250);
    }
    step(`guest: ${QUIET_MS} ms after the release`, { audioFrames: arrived.audioFrames, audibleWindows: arrived.loud, picturesPainted: arrived.paints });
    const end = await last(owner);
    step("owner: at the end of that time", end);
    checks.microphoneNeverArrived = arrived.audioFrames === 0 && arrived.loud === 0;
    checks.noLiveMicrophoneTrackAtTheEnd = end.live.audio === 0 && end.pending.audio === 0;
    checks.microphoneReadsOffAtTheEnd = readsOff(end.mic.text) && end.mic.pressed === "false";
    if (mode === "late-grant") {
      checks.cameraNeverArrived = arrived.paints === 0;
      checks.noLiveCameraTrackAtTheEnd = end.live.video === 0 && end.pending.video === 0;
      checks.cameraReadsOffAtTheEnd = readsOff(end.cam.text) && end.cam.pressed === "false";
      const w = await watch(owner);
      // A late track is stopped at once: no sample after the answers shows one live.
      checks.lateTracksStoppedAtOnce = w.samples.filter((s) => s.t > releasedAt + 200).every((s) => s.live.audio === 0 && s.live.video === 0);
    }
    // The check can hear: switched on, the microphone arrives.
    await owner.click("#toggle-mic");
    if (mode === "late-grant") await owner.click("#toggle-camera");
    const back = await until(poll, (a) => a.audio !== undefined && (mode !== "late-grant" || a.video !== undefined), 30000, 250);
    step("guest: after switching on", { audioFrames: back.audioFrames, picturesPainted: back.paints });
    checks.microphoneArrivesWhenSwitchedOn = back.audio !== undefined;
  } else {
    const got = await until(poll, (a) => a.audio !== undefined && a.video !== undefined, 40000, 100);
    step("guest: media of the owner arrived", { audioMsAfterJoin: got.audio && got.audio - pressedJoinAt, videoMsAfterJoin: got.video && got.video - pressedJoinAt, audioMsAfterRelease: releasedAt && got.audio && got.audio - releasedAt });
    checks.audioArrived = got.audio !== undefined;
    checks.videoArrived = got.video !== undefined;
    await sleep(1500);
    step("owner: at the end", await last(owner));
  }

  // ---- Leave: from the press on, the page says nothing about a device and holds none ----
  const pressedLeaveAt = Date.now();
  await owner.click("#leave");
  await sleep(1500);
  const after = (await watch(owner)).after;
  step("owner: after Leave was pressed", { samples: after.length, firstMsAfterThePress: after[0] && after[0].t - pressedLeaveAt, first: after[0], last: after.at(-1) });
  checks.afterLeaveNothingIsSaidAboutADevice = after.length > 5 && after.every((a) => [...a.lines, ...a.buttons].every((x) => x === null));
  checks.afterLeaveNoTrackIsHeld = after.length > 5 && after.every((a) => a.live.audio === 0 && a.live.video === 0);

  // ---- every sample against the rule ----
  const w = await watch(owner);
  const samples = w.samples.filter((s) => s.t >= pressedJoinAt);
  const pressedOn = (id, from, to) => w.presses.some((p) => p.id === id && p.t >= from && p.t <= to);
  const device = (key, kind, button, arrivedAt) => {
    const offWhileHeld = samples.filter((s) => (readsOff(s[key].text) || (s[key].button.includes(":") && readsOff(s[key].button))) && (s.live[kind] > 0 || s.pending[kind] > 0));
    // Read "off", and media of it arrived later with no press of its own button in between.
    const offThenArrived = arrivedAt === undefined ? [] : samples.filter((s) => s.t < arrivedAt && readsOff(s[key].text) && !pressedOn(button, s.t, arrivedAt));
    const liveEarly = arrivedAt === undefined ? samples.filter((s) => /\blive\b/i.test(s[key].text)) : [];
    const starting = samples.filter((s) => /starting/i.test(s[key].text));
    return { offWhileHeld, offThenArrived, liveEarly, starting, said: [...new Set(samples.map((s) => says(s[key])))] };
  };
  const firstMedia = quietUntil ? { audio: undefined, video: undefined } : arrived;
  const mic = device("mic", "audio", "toggle-mic", firstMedia.audio);
  const cam = device("cam", "video", "toggle-camera", firstMedia.video);
  step("owner: every different thing the microphone line and button said, in order", mic.said);
  step("owner: every different thing the camera line and button said, in order", cam.said);
  step("owner: samples", {
    count: samples.length,
    presses: w.presses.filter((p) => p.t >= pressedJoinAt).map((p) => ({ id: p.id, msAfterJoin: p.t - pressedJoinAt })),
    microphoneOffWhileHeldOrRequested: mic.offWhileHeld.length,
    microphoneOffBeforeItArrivedUnpressed: mic.offThenArrived.length,
    microphoneFirstOffWhileHeld: mic.offWhileHeld[0] && { msAfterJoin: mic.offWhileHeld[0].t - pressedJoinAt, says: says(mic.offWhileHeld[0].mic), live: mic.offWhileHeld[0].live, pending: mic.offWhileHeld[0].pending },
    msMicrophoneReadOffWhileHeld: mic.offWhileHeld.length * 50,
    cameraOffWhileHeldOrRequested: cam.offWhileHeld.length,
    cameraOffBeforeItArrivedUnpressed: cam.offThenArrived.length,
    cameraFirstOffWhileHeld: cam.offWhileHeld[0] && { msAfterJoin: cam.offWhileHeld[0].t - pressedJoinAt, says: says(cam.offWhileHeld[0].cam), live: cam.offWhileHeld[0].live, pending: cam.offWhileHeld[0].pending },
  });
  checks.sampled = samples.length > 20;
  checks.microphoneNeverOffWhileHeldOrRequested = mic.offWhileHeld.length === 0;
  checks.cameraNeverOffWhileHeldOrRequested = cam.offWhileHeld.length === 0;
  checks.microphoneNeverOffBeforeItArrivedUnpressed = mic.offThenArrived.length === 0;
  checks.cameraNeverOffBeforeItArrivedUnpressed = cam.offThenArrived.length === 0;
  if (mode === "worklet" || mode === "off-during") {
    // While the worklet is held and the choice is on, the line and the button both say starting.
    const held = samples.filter((s) => s.live.audio > 0 && s.mic.pressed === "true" && s.t < releasedAt);
    checks.microphoneSaidStartingWhileHeld = held.length > 5 && held.every((s) => /starting/i.test(s.mic.text) && /starting/i.test(s.mic.button));
    checks.microphoneNotLiveBeforeTheRelease = samples.filter((s) => s.t < releasedAt).every((s) => !/\blive\b/i.test(s.mic.text));
  }
  if (mode === "failed") {
    const before = samples.filter((s) => s.state === "reconnect_failed");
    checks.afterTheFailedDialBothReadOn = before.length > 5 && before.every((s) => /\bon\b/i.test(s.mic.text) && /\bon\b/i.test(s.cam.text) && s.mic.pressed === "true" && s.cam.pressed === "true");
    // Between Join and the Leave that ends the run.
    const between = w.presses.filter((p) => p.t > pressedJoinAt + 50 && p.id !== "leave");
    checks.onlyReconnectWasPressed = between.length === 1 && between[0].id === "reconnect";
  }
  if (mode === "late-grant") {
    // Each device by its own request: the browser answers the two one after the other.
    const mics = samples.filter((s) => s.pending.audio > 0 && s.mic.pressed === "false");
    const cams = samples.filter((s) => s.pending.video > 0 && s.cam.pressed === "false");
    checks.microphoneSaidSwitchingOffWhileItsRequestWasOutstanding = mics.length > 5 && mics.every((s) => /switching off/i.test(s.mic.text) && /switching off/i.test(s.mic.button));
    checks.cameraSaidSwitchingOffWhileItsRequestWasOutstanding = cams.length > 5 && cams.every((s) => /switching off/i.test(s.cam.text) && /switching off/i.test(s.cam.button));
  }
  if (!quietUntil) {
    const end = samples.at(-1);
    checks.bothLiveAtTheEnd = /\blive\b/i.test(end.mic.text) && /\blive\b/i.test(end.cam.text) && /live/i.test(end.mic.button) && /live/i.test(end.cam.button);
  }
  r.out.samples = samples.map((s) => ({ ms: s.t - pressedJoinAt, state: s.state, mic: s.mic, cam: s.cam, live: s.live, pending: s.pending }));
} catch (e) {
  r.fail(e);
} finally {
  await r.close();
}
process.exit(r.finish(`device-state-${mode}-${ownerKind}-owner.json`) ? 0 : 1);
