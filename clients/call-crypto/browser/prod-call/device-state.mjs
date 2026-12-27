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
// Two cases watch the GUEST's page instead, across a Leave and a second Join in the same document
// (bead mjolnir-hqdn.9; review 2026-12-27 of repair 3, P0). The browser's answers to the camera,
// microphone and (rejoin-off) screen requests are held, each on its own:
//
//         rejoin-off  the review's steps. Join; switch all three off while their requests are
//                     unanswered; Leave; the same invite from the home view; Join and at once
//                     switch camera and microphone off. Three seconds of samples with nothing
//                     answered; then the three answers one at a time. Each control must read
//                     "switching off" until its own answer and "off" only after it; nothing may
//                     arrive at the owner. Then both are switched on, and arrive.
//         rejoin-on   Join; Leave with both requests unanswered; the same invite; Join, nothing
//                     else pressed. While the first call's requests are unanswered the page must
//                     not ask the browser a second time, and must read "starting". Then the
//                     answers: the first call's tracks must end unused, the second call must ask
//                     once per device, and its camera and microphone must arrive at the owner.
//
// The rule checked on every sample, for each device: the page does not read "off" (or "muted")
// while a track of the device is live or a request for it is outstanding; and it does not read
// "off" at any time before media of that device arrives at the guest unless the device's own
// button was pressed in between. "Live" is not said before anything of it has arrived. Every case
// ends with Leave: from that press on, no device line or button is on the page and no track is held.
import { OBSERVE, sampleInPage } from "./observe.mjs";
import { attr, DEVICES, DIAL, run, sleep, until } from "./lib.mjs";

const [ownerKind, guestKind, mode, outDir] = process.argv.slice(2);
if (!["worklet", "failed", "off-during", "late-grant", "rejoin-off", "rejoin-on"].includes(mode) || !outDir) throw new Error("usage: device-state.mjs <owner> <guest> <worklet|failed|off-during|late-grant|rejoin-off|rejoin-on> <out dir>");
const HOLD_MS = Number(process.env.HOLD_MS ?? 4500);
const QUIET_MS = Number(process.env.QUIET_MS ?? 8000);

/**
 * In the watched page, before any page script: hold the capture worklet or the device grants until
 * released, count device requests (every one made, those outstanding now, the most outstanding at
 * once), record presses, and sample what is shown. `display`: screen sharing is a canvas, asked
 * for and held like the other two (a headless browser has no picker).
 *
 * A sample belongs to the call it was taken in: `call` is how many times Join was pressed. After a
 * Leave, until the next Join, what is still on the page goes to `after` instead.
 */
const WATCH = (holdWorklet, holdGrant, display = false) => `(() => {
  let openW;
  const open = {}, gate = {};
  const gateW = ${holdWorklet} ? new Promise((r) => (openW = r)) : Promise.resolve();
  for (const k of ["video", "audio", "screen"]) gate[k] = ${holdGrant} ? new Promise((r) => (open[k] = r)) : Promise.resolve();
  const W = (globalThis[Symbol.for("mjolnir.watch")] = { samples: [], after: [], presses: [], pending: { video: 0, audio: 0, screen: 0 }, calls: { video: 0, audio: 0, screen: 0 }, most: { video: 0, audio: 0, screen: 0 }, display: [], worklets: 0,
    releaseWorklet() { openW?.(); }, releaseGrants() { for (const k in open) open[k](); }, release(k) { open[k]?.(); } });
  if (globalThis.AudioWorklet) {
    const add = AudioWorklet.prototype.addModule;
    AudioWorklet.prototype.addModule = async function (...a) { W.worklets++; await gateW; return add.apply(this, a); };
  }
  const asking = async (k, ask) => {
    W.calls[k]++;
    W.pending[k]++;
    W.most[k] = Math.max(W.most[k], W.pending[k]);
    try { await gate[k]; return await ask(); } finally { W.pending[k]--; }
  };
  const md = navigator.mediaDevices;
  if (md) {
    const gum = md.getUserMedia.bind(md);
    md.getUserMedia = (c) => asking(c && c.audio ? "audio" : "video", () => gum(c));
    if (${display}) md.getDisplayMedia = () => asking("screen", async () => {
      const c = document.createElement("canvas");
      c.width = 320; c.height = 180;
      const g = c.getContext("2d");
      let n = 0;
      setInterval(() => { g.fillStyle = n++ % 2 ? "#135" : "#531"; g.fillRect(0, 0, 320, 180); }, 200);
      const stream = c.captureStream(5);
      W.display.push(...stream.getTracks());
      return stream;
    });
  }
  document.addEventListener("click", (e) => { const id = e.target && e.target.id; if (id) W.presses.push({ t: Date.now(), id }); }, true);
  const read = (line, button) => {
    const l = document.querySelector(line), b = document.querySelector(button);
    return l && b ? { text: l.textContent, code: l.dataset.code ?? "", phase: l.dataset.phase ?? "", pressed: b.getAttribute("aria-pressed"), button: b.textContent, buttonPhase: b.dataset.phase ?? "" } : null;
  };
  const words = (q) => document.querySelector(q)?.textContent ?? null;
  const pressed = (id) => W.presses.filter((p) => p.id === id).length;
  setInterval(() => {
    const v = globalThis[Symbol.for("mjolnir.devices")];
    const live = { ...(v ? v.live() : { video: 0, audio: 0 }), screen: W.display.filter((t) => t.readyState === "live").length };
    const call = pressed("join");
    // After Leave is pressed: whatever is still on the page about a device, and what is still held.
    if (pressed("leave") >= call && call > 0) {
      if (W.after.length < 400) W.after.push({ t: Date.now(), call, state: document.querySelector("#app")?.dataset.state ?? "", lines: [words("#audio-state"), words("#video-state"), words("#screen-state")], buttons: [words("#toggle-mic"), words("#toggle-camera"), words("#toggle-screen")], live, pending: { ...W.pending } });
      return;
    }
    const mic = read("#audio-state", "#toggle-mic"), cam = read("#video-state", "#toggle-camera"), scr = read("#screen-state", "#toggle-screen");
    if (!mic || !cam || W.samples.length > 6000) return;
    W.samples.push({ t: Date.now(), call, state: document.querySelector("#app")?.dataset.state ?? "", mic, cam, scr, live, pending: { ...W.pending } });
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
const switchingOff = (x) => /switching off|stopping/i.test(x.text) && /switching off|stopping/i.test(x.button);

// ---------- Leave, then Join again in the same document (mjolnir-hqdn.9) ----------
if (mode.startsWith("rejoin")) {
  const off = mode === "rejoin-off";
  const KINDS = [["cam", "video", "camera"], ["mic", "audio", "microphone"], ...(off ? [["scr", "screen", "screen share"]] : [])];
  try {
    const owner = await r.open("owner", ownerKind, [OBSERVE]);
    const link = await r.ownerReady(owner);
    await owner.click("#join");
    if ((await until(() => attr(owner, "#app", "data-state"), (s) => s === "connected", 30000)) !== "connected") throw new Error("the owner did not connect");
    const guest = await r.open("guest", guestKind, [DEVICES, WATCH(false, true, off)]);
    await guest.goto(link);
    await until(() => attr(guest, "#app", "data-state"), (s) => s === "guest_ready", 20000);
    const pending = () => watch(guest).then((w) => w.pending);
    const seenByOwner = { audioFrames: 0, loud: 0, paints: 0, videoFrames: 0, audio: undefined, video: undefined };
    const poll = async () => {
      const g = await guestGot(owner);
      seenByOwner.audioFrames = g.audioDecoded;
      seenByOwner.videoFrames = g.videoFrames;
      seenByOwner.loud += g.loud;
      seenByOwner.paints = g.paints;
      if (seenByOwner.audio === undefined && g.audioDecoded > 0) seenByOwner.audio = Date.now();
      if (seenByOwner.video === undefined && g.paints > 0) seenByOwner.video = Date.now();
      return seenByOwner;
    };

    // ---- the first call: every request unanswered ----
    const joinedAt = Date.now();
    await guest.click("#join");
    await until(pending, (p) => p.audio > 0 && p.video > 0, 30000, 50);
    if (off) {
      await guest.click("#toggle-screen");
      await until(pending, (p) => p.screen > 0, 10000, 50);
    }
    await sleep(500);
    step("first call: the requests are unanswered", await last(guest));
    if (off) {
      await guest.click("#toggle-camera");
      await guest.click("#toggle-mic");
      await guest.click("#toggle-screen");
      await sleep(700);
      const s = await last(guest);
      step("first call: all three switched off, nothing answered", s);
      checks.firstCallReadSwitchingOff = KINDS.every(([key]) => switchingOff(s[key]));
    }
    const leftAt = Date.now();
    await guest.click("#leave");
    await guest.waitForSelector("#invite-paste", { timeout: 10000 });
    const homeAfterMs = Date.now() - leftAt;
    await sleep(600);
    const gone = (await watch(guest)).after;
    step("after Leave: the home view", { msUntilTheHomeView: homeAfterMs, samples: gone.length, last: gone.at(-1) });
    checks.leaveDidNotWaitForTheBrowser = homeAfterMs < 5000 && gone.length > 5 && gone.every((a) => a.pending.audio > 0 && a.pending.video > 0);
    checks.afterLeaveNothingIsSaidAboutADevice = gone.length > 5 && gone.every((a) => [...a.lines, ...a.buttons].every((x) => x === null));

    // ---- the second call: the same invite, the same document ----
    await guest.fill("#invite-paste", link);
    await guest.click("#invite-join");
    await until(() => attr(guest, "#app", "data-state"), (s) => s === "guest_ready", 20000);
    const rejoinedAt = Date.now();
    // One turn of the page, as in the review: Join, and at once both off.
    if (off) await guest.evaluate(() => ["join", "toggle-camera", "toggle-mic"].forEach((id) => document.getElementById(id).click()));
    else await guest.click("#join");
    await sleep(3000);
    await poll();
    const unanswered = await watch(guest);
    const second = (w) => w.samples.filter((s) => s.call === 2);
    step("second call: three seconds in, nothing answered", { ...second(unanswered).at(-1), samples: second(unanswered).length, requestsMadeInAll: unanswered.calls, mostAtOnce: unanswered.most });
    checks.sameDocument = unanswered.presses.filter((p) => p.id === "join").length === 2 && unanswered.samples.some((s) => s.call === 1);
    checks.fiftySamplesBeforeAnyAnswer = second(unanswered).length >= 50 && second(unanswered).every((s) => s.pending.audio > 0 && s.pending.video > 0);
    // The second call asks for nothing while the first call's requests are unanswered.
    checks.browserAskedOncePerDeviceWhileUnanswered = unanswered.calls.video === 1 && unanswered.calls.audio === 1 && unanswered.calls.screen === (off ? 1 : 0);

    // ---- the answers, one at a time ----
    const answeredAt = {};
    for (const [key, kind, name] of KINDS) {
      answeredAt[kind] = Date.now();
      await guest.evaluate((k) => globalThis[Symbol.for("mjolnir.watch")].release(k), kind);
      if (off) {
        await sleep(800);
        step(`second call: 800 ms after the browser answered the ${name} request`, await last(guest));
      } else {
        // The first call's track ends unused; the second call asks, and its own track arrives.
        const got = await until(poll, (a) => (kind === "video" ? a.video : a.audio) !== undefined, 40000, 100);
        step(`owner: the guest's ${name} arrived`, { msAfterTheAnswer: got[kind] && got[kind] - answeredAt[kind], ...(await last(guest)) });
      }
    }

    let switchedOnAt = Infinity;
    const tracks = () => guest.evaluate(() => ({ devices: globalThis[Symbol.for("mjolnir.devices")].tracks.map((t) => ({ kind: t.kind, state: t.readyState })), display: globalThis[Symbol.for("mjolnir.watch")].display.map((t) => t.readyState) }));
    if (off) {
      const quietUntil = Date.now() + QUIET_MS;
      while (Date.now() < quietUntil) {
        await poll();
        await sleep(250);
      }
      const end = await last(guest);
      const t = await tracks();
      step(`owner: ${QUIET_MS} ms after the last answer`, { audioFrames: seenByOwner.audioFrames, audibleWindows: seenByOwner.loud, videoFrames: seenByOwner.videoFrames, picturesPainted: seenByOwner.paints });
      step("second call: at the end of that time", { ...end, tracks: t });
      checks.nothingOfTheGuestArrived = seenByOwner.audioFrames === 0 && seenByOwner.loud === 0 && seenByOwner.videoFrames === 0 && seenByOwner.paints === 0;
      checks.everyLateTrackWasStopped = t.devices.length === 2 && t.display.length === 1 && [...t.devices.map((x) => x.state), ...t.display].every((x) => x === "ended");
      checks.allThreeReadOffAtTheEnd = KINDS.every(([key]) => readsOff(end[key].button) && end[key].pressed === "false");
      checks.theSecondCallAskedForNothing = (await watch(guest)).calls.video === 1 && (await watch(guest)).calls.audio === 1 && (await watch(guest)).calls.screen === 1;
      // The check can see and hear: switched on, both arrive.
      switchedOnAt = Date.now();
      await guest.click("#toggle-mic");
      await guest.click("#toggle-camera");
      const back = await until(poll, (a) => a.audio !== undefined && a.video !== undefined, 40000, 250);
      step("owner: after the guest switched both on", { audioFrames: back.audioFrames, picturesPainted: back.paints });
      checks.bothArriveWhenSwitchedOn = back.audio !== undefined && back.video !== undefined;
    } else {
      await sleep(1500);
      const end = await last(guest);
      const t = await tracks();
      const w = await watch(guest);
      step("second call: at the end", { ...end, tracks: t, requestsMadeInAll: w.calls, mostAtOnce: w.most });
      checks.bothArrived = seenByOwner.audio !== undefined && seenByOwner.video !== undefined;
      // Per device: the first call's track ended, and exactly one, the second call's, is live.
      const by = (kind) => t.devices.filter((x) => x.kind === kind).map((x) => x.state);
      checks.firstCallTracksEndedUnused = by("video")[0] === "ended" && by("audio")[0] === "ended";
      checks.oneLiveTrackPerDevice = by("video").filter((x) => x === "live").length === 1 && by("audio").filter((x) => x === "live").length === 1;
      checks.askedOncePerCall = w.calls.video === 2 && w.calls.audio === 2;
      checks.neverTwoRequestsForOneDeviceAtOnce = w.most.video === 1 && w.most.audio === 1;
      checks.bothLiveAtTheEnd = /\blive\b/i.test(end.mic.text) && /\blive\b/i.test(end.cam.text) && /live/i.test(end.mic.button) && /live/i.test(end.cam.button);
    }

    const leaveAgainAt = Date.now();
    await guest.click("#leave");
    await sleep(1500);
    const afterSecond = (await watch(guest)).after.filter((a) => a.t >= leaveAgainAt);
    checks.afterTheSecondLeaveNothingIsSaidOrHeld = afterSecond.length > 5 && afterSecond.every((a) => [...a.lines, ...a.buttons].every((x) => x === null) && a.live.audio === 0 && a.live.video === 0 && a.live.screen === 0);

    // ---- every sample of both calls against the rule ----
    const w = await watch(guest);
    const samples = w.samples.filter((s) => s.t >= joinedAt);
    const report = {};
    for (const [key, kind, name] of KINDS) {
      // Reads off in its line or on its button while a request for it is unanswered or a track of it is live.
      const offWhile = samples.filter((s) => (readsOff(s[key].text) || readsOff(s[key].button)) && (s.pending[kind] > 0 || s.live[kind] > 0));
      // Up to the presses that switch both on at the end, which ask the browser again.
      const inSecond = samples.filter((s) => s.call === 2 && s.t < switchedOnAt);
      report[name] = {
        samplesReadingOffWhileRequestedOrHeld: offWhile.length,
        firstSuch: offWhile[0] && { call: offWhile[0].call, msAfterTheSecondJoin: offWhile[0].t - rejoinedAt, says: says(offWhile[0][key]), pending: offWhile[0].pending, live: offWhile[0].live },
        saidInTheSecondCall: [...new Set(samples.filter((s) => s.call === 2).map((s) => says(s[key])))],
      };
      checks[`${key}NeverOffWhileRequestedOrHeld`] = offWhile.length === 0;
      if (off) {
        // Until its own answer: switching off. After it: off. Whatever the other two are doing.
        const until_ = inSecond.filter((s) => s.pending[kind] > 0);
        const from = inSecond.filter((s) => s.pending[kind] === 0 && s.live[kind] === 0 && s.t < answeredAt.screen + 800);
        checks[`${key}ReadSwitchingOffUntilItsOwnAnswer`] = until_.length > 20 && until_.every((s) => switchingOff(s[key]));
        checks[`${key}ReadOffFromItsOwnAnswer`] = from.length > 5 && from.every((s) => readsOff(s[key].button) && !switchingOff(s[key]));
      } else {
        // On throughout: starting until it is live. Never off, and never "not started" while asked for.
        const before = inSecond.filter((s) => s.pending[kind] > 0);
        checks[`${key}ReadStartingWhileRequested`] = before.length > 20 && before.every((s) => /starting/i.test(s[key].text) && /starting/i.test(s[key].button));
      }
    }
    step("every sample of both calls", { count: samples.length, inTheSecondCall: samples.filter((s) => s.call === 2).length, presses: w.presses.filter((p) => p.t >= joinedAt).map((p) => ({ id: p.id, msAfterTheFirstJoin: p.t - joinedAt })), ...report });
    checks.sampled = samples.length > 100;
    r.out.samples = samples.map((s) => ({ ms: s.t - joinedAt, call: s.call, state: s.state, mic: s.mic, cam: s.cam, scr: s.scr, live: s.live, pending: s.pending }));
  } catch (e) {
    r.fail(e);
  } finally {
    await r.close();
  }
  process.exit(r.finish(`device-state-${mode}-${guestKind}-rejoining.json`) ? 0 : 1);
}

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
    // Between Join and the Leave that ends the run. By what was pressed, not by a margin of time:
    // on a busy machine the press on Join is recorded later than the driver's clock for it.
    const between = w.presses.filter((p) => p.t >= pressedJoinAt && p.id !== "join" && p.id !== "leave");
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
