// SPDX-License-Identifier: AGPL-3.0-or-later
// A camera or microphone the person switched off is not captured or sent on any way into a call
// (bead mjolnir-hqdn.1; review 2026-12-27 of the repair, P0). Two people, one short call,
// synthetic media. Acts only as a client, like drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node mute-retry.mjs <owner: brave|firefox> <guest: brave|firefox> <path> <off> <out dir>
//
//   path   failed   the owner's first WebTransport session is refused; the owner switches off, then
//                   presses Reconnect twice in one turn (the review's steps)
//          pending  the owner's first session is held open before it is ready; the owner switches
//                   off while the page is still connecting; then the session is let through
//          joined   the owner joins normally with everything on, the guest sees and hears them; the
//                   owner switches off and presses Reconnect
//   off    both | camera | microphone
//
// Expected, for each thing switched off: the owner's button stays off and its line says muted; the
// owner's browser is never asked for that device after the switch (getUserMedia is counted, and no
// track of that kind is live); the guest's decoder is handed no frame of that kind, nothing is
// painted, nothing audible plays, for OFF_SECONDS. For a thing left on: it arrives. Then the owner
// switches on what was off, and it arrives.
import { OBSERVE, sampleInPage } from "./observe.mjs";
import { attr, run, sleep, textOf, until } from "./lib.mjs";

const [ownerKind, guestKind, path, off, outDir] = process.argv.slice(2);
if (!["failed", "pending", "joined"].includes(path) || !["both", "camera", "microphone"].includes(off) || !outDir) throw new Error("usage: mute-retry.mjs <owner> <guest> <failed|pending|joined> <both|camera|microphone> <out dir>");
const OFF_SECONDS = Number(process.env.OFF_SECONDS ?? 12);
const camOff = off !== "microphone";
const micOff = off !== "camera";

// How the owner's sessions open. `refuse`: this many constructions throw. `hold`: every session's
// `ready` waits for release() (all of them: the pinned library opens a second one after 500 ms).
const DIAL = (refuse, hold) => `(() => {
  const N = WebTransport;
  let open;
  const gate = ${hold} ? new Promise((r) => (open = r)) : Promise.resolve();
  const D = (globalThis[Symbol.for("mjolnir.dials")] = { refused: 0, constructed: 0, ready: 0, left: ${refuse}, release() { open?.(); } });
  globalThis.WebTransport = new Proxy(N, { construct(t, args, nt) {
    if (D.left > 0) { D.left--; D.refused++; throw new DOMException("refused by the test", "NetworkError"); }
    D.constructed++;
    const wt = Reflect.construct(t, args, nt);
    const ready = gate.then(() => wt.ready);
    ready.then(() => D.ready++, () => {});
    return new Proxy(wt, { get(o, k) { if (k === "ready") return ready; const v = o[k]; return typeof v === "function" ? v.bind(o) : v; } });
  } });
})();`;
// Every request for a device, and every track the page was given.
const DEVICES = `(() => {
  const V = (globalThis[Symbol.for("mjolnir.devices")] = { asked: { video: 0, audio: 0, screen: 0 }, tracks: [],
    live() { const n = { video: 0, audio: 0 }; for (const t of this.tracks) if (t.readyState === "live") n[t.kind]++; return n; } });
  const md = navigator.mediaDevices;
  if (!md) return;
  const gum = md.getUserMedia.bind(md);
  md.getUserMedia = async (c) => {
    if (c && c.video) V.asked.video++;
    if (c && c.audio) V.asked.audio++;
    const s = await gum(c);
    V.tracks.push(...s.getTracks());
    return s;
  };
})();`;

const r = await run("mute-retry", outDir, { path, off, owner: ownerKind, guest: guestKind });
const { checks, step } = r;
const pressed = (page, id) => attr(page, id, "aria-pressed");
const ownerSays = async (page) => ({
  state: await attr(page, "#app", "data-state"),
  camera: { pressed: await pressed(page, "#toggle-camera"), code: await attr(page, "#video-state", "data-code"), text: await textOf(page, "#video-state") },
  microphone: { pressed: await pressed(page, "#toggle-mic"), code: await attr(page, "#audio-state", "data-code"), text: await textOf(page, "#audio-state") },
  ...(await page.evaluate(() => {
    const v = globalThis[Symbol.for("mjolnir.devices")];
    const d = globalThis[Symbol.for("mjolnir.dials")];
    return { asked: { ...v.asked }, live: v.live(), dials: { refused: d.refused, constructed: d.constructed, ready: d.ready } };
  })),
});
/** What reached the guest since the last call: frames handed to its decoders, pictures painted, audible windows. */
const guestGot = async (page) => {
  const s = await page.evaluate(sampleInPage);
  return {
    videoFrames: s.peers.reduce((n, p) => n + (p.frames || 0), 0),
    paints: s.peers.reduce((n, p) => n + (p.paints || 0), 0),
    videoDecoded: s.decoders.VideoDecoder?.outputs ?? 0,
    audioDecoded: s.decoders.AudioDecoder?.outputs ?? 0,
    loud: s.audio.reduce((n, a) => n + a.loudWindows, 0),
    maxRms: Math.max(0, ...s.audio.map((a) => a.maxRms)),
    says: s.peerVideo.join(","),
    row: s.peers.length,
  };
};

try {
  const owner = await r.open("owner", ownerKind, [OBSERVE, DIAL(path === "failed" ? 1 : 0, path === "pending"), DEVICES]);
  const link = await r.ownerReady(owner);
  const guest = await r.open("guest", guestKind, [OBSERVE]);
  const switchOff = async () => {
    if (camOff) await owner.click("#toggle-camera");
    if (micOff) await owner.click("#toggle-mic");
  };
  await owner.click("#join");

  if (path === "failed") {
    await until(() => attr(owner, "#status", "data-code"), (c) => c === "reconnect_failed", 30000);
    await switchOff();
    step("owner: first join failed, then switched off", await ownerSays(owner));
    // Twice in one turn, as in the review.
    await owner.evaluate(() => {
      const b = document.querySelector("#reconnect");
      b.click();
      b.click();
    });
  } else if (path === "pending") {
    await until(() => owner.evaluate(() => globalThis[Symbol.for("mjolnir.dials")].constructed), (n) => n >= 1, 15000, 50);
    await switchOff();
    step("owner: switched off while still connecting", await ownerSays(owner));
    await owner.evaluate(() => globalThis[Symbol.for("mjolnir.dials")].release());
  }
  await until(() => attr(owner, "#app", "data-state"), (s) => s === "connected", 30000);
  step("owner: in the call", await ownerSays(owner));
  if ((await r.guestJoin(guest, link)) !== "connected") throw new Error("the guest did not connect");

  if (path === "joined") {
    // First everything on, seen and heard by the guest; then off, then Reconnect.
    const seen = await until(() => guestGot(guest), (g) => g.paints > 2 && g.loud > 0, 30000, 500);
    step("guest: sees and hears the owner before anything is switched off", seen);
    checks.mediaBeforeSwitchingOff = seen.paints > 2;
    await switchOff();
    await sleep(2500); // what was already on its way plays out
    await guestGot(guest); // restart the audio windows
    step("owner: switched off in the call", await ownerSays(owner));
    await owner.evaluate(() => {
      const b = document.querySelector("#reconnect");
      b.click();
      b.click();
    });
    await until(() => owner.evaluate(() => globalThis[Symbol.for("mjolnir.dials")].ready), (n) => n >= 2, 30000);
    await until(() => attr(owner, "#app", "data-state"), (s) => s === "connected", 30000);
    step("owner: reconnected", await ownerSays(owner));
  } else {
    // The guest is connected and has the owner's stream: a row for them, or their line.
    await until(() => guest.evaluate(() => document.querySelectorAll("#peer-states li").length), (n) => n > 0, 20000);
  }

  // ---- off: what the owner's browser does and what reaches the guest ----
  const asked0 = (await ownerSays(owner)).asked;
  const base = await guestGot(guest);
  const series = [];
  const begin = Date.now();
  while (Date.now() - begin < OFF_SECONDS * 1000) {
    await sleep(500);
    series.push({ ...(await guestGot(guest)), owner: await ownerSays(owner) });
  }
  const last = series.at(-1);
  const sum = (k) => series.reduce((n, x) => n + x[k], 0);
  const got = { videoFrames: last.videoFrames - base.videoFrames, paints: last.paints - base.paints, videoDecoded: last.videoDecoded - base.videoDecoded, audioDecoded: last.audioDecoded - base.audioDecoded, loudWindows: sum("loud"), maxRms: Math.max(...series.map((x) => x.maxRms)), guestSays: [...new Set(series.map((x) => x.says))] };
  step(`${OFF_SECONDS} s with ${off} off: what reached the guest`, got);
  step("owner at the end of that time", last.owner);
  const o = series.map((x) => x.owner);
  if (camOff) {
    checks.cameraButtonStaysOff = o.every((x) => x.camera.pressed === "false");
    checks.cameraLineSaysOff = o.every((x) => x.camera.code === "video_disabled");
    checks.cameraNeverAskedFor = path === "joined" ? last.owner.asked.video === asked0.video : last.owner.asked.video === 0;
    checks.noLiveCameraTrack = o.every((x) => x.live.video === 0);
    checks.guestGotNoVideoFrame = got.videoFrames === 0 && got.videoDecoded === 0;
    checks.guestPaintedNothing = got.paints === 0;
    checks.guestNeverSaysPlaying = series.every((x) => !/peer_video_playing/.test(x.says));
  } else {
    checks.cameraStillArrives = got.paints > 2 && o.every((x) => x.camera.pressed === "true");
  }
  if (micOff) {
    checks.microphoneButtonStaysOff = o.every((x) => x.microphone.pressed === "false");
    checks.microphoneLineSaysOff = o.every((x) => x.microphone.code === "audio_disabled");
    checks.microphoneNeverAskedFor = path === "joined" ? last.owner.asked.audio === asked0.audio : last.owner.asked.audio === 0;
    checks.noLiveMicrophoneTrack = o.every((x) => x.live.audio === 0);
    checks.guestHeardNothing = got.loudWindows === 0;
    checks.guestGotNoAudioFrame = got.audioDecoded === 0;
  } else {
    checks.microphoneStillHeard = got.loudWindows > 0 && o.every((x) => x.microphone.pressed === "true");
  }
  // One join, whatever was pressed: the publisher exists once.
  checks.sessionsOpenedAsExpected = path === "joined" ? last.owner.dials.ready === 2 : last.owner.dials.ready === 1;

  // ---- on again ----
  if (camOff) await owner.click("#toggle-camera");
  if (micOff) await owner.click("#toggle-mic");
  const on0 = await guestGot(guest);
  let loud = 0;
  const back = await until(
    async () => {
      const g = await guestGot(guest);
      loud += g.loud;
      return { ...g, loudSince: loud };
    },
    (g) => (!camOff || (g.paints - on0.paints >= 3 && /peer_video_playing/.test(g.says))) && (!micOff || g.loudSince > 0),
    30000,
    500,
  );
  const after = await ownerSays(owner);
  step("switched on again: the guest", { paints: back.paints - on0.paints, videoFrames: back.videoFrames - on0.videoFrames, loudWindows: back.loudSince, says: back.says });
  step("switched on again: the owner", after);
  if (camOff) checks.cameraArrivesWhenSwitchedOn = back.paints - on0.paints >= 3 && /peer_video_playing/.test(back.says) && after.camera.pressed === "true" && after.camera.code === "video_live";
  if (micOff) checks.microphoneHeardWhenSwitchedOn = back.loudSince > 0 && after.microphone.pressed === "true" && after.microphone.code === "audio_live";
  r.out.series = series;
  await guest.click("#leave").catch(() => {});
  await owner.click("#leave").catch(() => {});
} catch (e) {
  r.fail(e);
} finally {
  await r.close();
}
process.exit(r.finish(`mute-retry-${path}-${off}-${ownerKind}-owner.json`) ? 0 : 1);
