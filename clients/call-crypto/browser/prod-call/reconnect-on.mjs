// SPDX-License-Identifier: AGPL-3.0-or-later
// A sender who switches both devices off, presses Reconnect and switches them on again is seen and
// heard again (bead mjolnir-hqdn.10). Two people, one short call, synthetic media. Acts only as a
// client, like drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node reconnect-on.mjs <owner: brave|firefox> <guest: brave|firefox> <out dir>
//
//   OFF_SECONDS   how long both stay off after Reconnect (default 8)
//   ON_SECONDS    how long the guest is watched after both are switched on again (default 30)
//   CODEC_SWITCH=1  the owner's browser accepts only H.264 Constrained Baseline for the first
//                 camera and only Main or High for the second, so the second camera is sent under
//                 a new track name (`video/1`): the pinned publisher gives new media a new name
//   RECONNECT=0   Reconnect is not pressed: the two devices are only switched off and on
//
// The steps are mute-retry.mjs `joined both`. What this driver adds is where the media stops when
// it does not arrive: for every WebTransport session of both pages, the streams opened in each
// direction by time, so that "the sender sends nothing on its new session", "the sender sends and
// the viewer receives nothing" and "the viewer receives and shows nothing" are three different
// records. The viewer's console is kept whole, with every number masked.
import { maskNumbers, OBSERVE, sampleInPage } from "./observe.mjs";
import { attr, DEVICES, DIAL, run, sleep, textOf, until } from "./lib.mjs";

const [ownerKind, guestKind, outDir] = process.argv.slice(2);
if (!ownerKind || !guestKind || !outDir) throw new Error("usage: reconnect-on.mjs <owner> <guest> <out dir>");
const OFF_SECONDS = Number(process.env.OFF_SECONDS ?? 8);
const ON_SECONDS = Number(process.env.ON_SECONDS ?? 30);
const CODEC_SWITCH = process.env.CODEC_SWITCH === "1";
const RECONNECT = process.env.RECONNECT !== "0";

/** The browser's answer for an H.264 profile the current turn does not allow becomes "unsupported". */
const CODECS = `(() => {
  const VE = globalThis.VideoEncoder;
  if (!VE) return;
  const turn = (globalThis[Symbol.for("mjolnir.codecs")] = { allow: /^avc1\\.42/ });
  const ask = VE.isConfigSupported.bind(VE);
  VE.isConfigSupported = async (c) => (/^avc1/.test(c.codec) && !turn.allow.test(c.codec) ? { supported: false, config: c } : ask(c));
})();`.replaceAll("\\\\", "\\");

/**
 * Per WebTransport session of a page, in the order they were made: when it was ready and closed,
 * and how many streams were opened by the page (`uniOut`: one per group of media it sends;
 * `bidiOut`: its subscriptions and announcement interest) and by the relay (`uniIn`: one per group
 * it receives; `bidiIn`: the relay's subscriptions to what this page publishes).
 */
const SESSIONS = `(() => {
  if (!globalThis.WebTransport) return;
  const all = (globalThis[Symbol.for("mjolnir.sessions")] = []);
  const t0 = performance.now();
  const at = () => Math.round(performance.now() - t0);
  const counted = (stream, bump) => {
    const getReader = stream.getReader.bind(stream);
    stream.getReader = (...a) => {
      const rd = getReader(...a);
      const read = rd.read.bind(rd);
      rd.read = async () => {
        const x = await read();
        if (!x.done) bump();
        return x;
      };
      return rd;
    };
  };
  globalThis.WebTransport = new Proxy(WebTransport, { construct(t, args, nt) {
    const wt = Reflect.construct(t, args, nt);
    const s = { made: at(), ready: null, closed: null, closeCalled: null, uniOut: 0, bidiOut: 0, uniIn: 0, bidiIn: 0, lastUniOut: null, lastUniIn: null, lastBidiIn: null };
    all.push(s);
    wt.ready.then(() => (s.ready = at()), () => (s.ready = -1));
    wt.closed.then(() => (s.closed = at()), () => (s.closed = at()));
    try {
      counted(wt.incomingUnidirectionalStreams, () => { s.uniIn++; s.lastUniIn = at(); });
      counted(wt.incomingBidirectionalStreams, () => { s.bidiIn++; s.lastBidiIn = at(); });
    } catch {}
    const uni = wt.createUnidirectionalStream.bind(wt);
    wt.createUnidirectionalStream = (...a) => { s.uniOut++; s.lastUniOut = at(); return uni(...a); };
    const bidi = wt.createBidirectionalStream.bind(wt);
    wt.createBidirectionalStream = (...a) => { s.bidiOut++; return bidi(...a); };
    const close = wt.close.bind(wt);
    wt.close = (...a) => { s.closeCalled = at(); return close(...a); };
    return wt;
  } });
})();`;

/** Path segments and track names derived from the call's key are shortened to four characters. */
const opaque = (t) => t.replace(/[A-Za-z0-9_-]{22,}/g, (m) => `${m.slice(0, 4)}…`).replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}\b/g, (m) => `epoch…${m.slice(-4)}`);
const r = await run("reconnect-on", outDir, { owner: ownerKind, guest: guestKind, offSeconds: OFF_SECONDS, onSeconds: ON_SECONDS, codecSwitch: CODEC_SWITCH, reconnect: RECONNECT });
const { checks, step } = r;
const pressed = (page, id) => attr(page, id, "aria-pressed");
const sessions = (page) => page.evaluate(() => (globalThis[Symbol.for("mjolnir.sessions")] ?? []).map((s) => ({ ...s })));
const ownerSays = async (page) => ({
  state: await attr(page, "#app", "data-state"),
  camera: { pressed: await pressed(page, "#toggle-camera"), code: await attr(page, "#video-state", "data-code"), text: await textOf(page, "#video-state") },
  microphone: { pressed: await pressed(page, "#toggle-mic"), code: await attr(page, "#audio-state", "data-code"), text: await textOf(page, "#audio-state") },
  ...(await page.evaluate(() => {
    const v = globalThis[Symbol.for("mjolnir.devices")];
    const p = globalThis[Symbol.for("mjolnir.prodcall")];
    return { asked: { ...v.asked }, live: v.live(), encoders: { video: p.decoders.VideoEncoder?.outputs ?? 0 } };
  })),
  sessions: await sessions(page),
});
const guestGot = async (page) => {
  const s = await page.evaluate(sampleInPage);
  return {
    videoFrames: s.peers.reduce((n, p) => n + (p.frames || 0), 0),
    paints: s.peers.reduce((n, p) => n + (p.paints || 0), 0),
    videoDecoded: s.decoders.VideoDecoder?.outputs ?? 0,
    audioDecoded: s.decoders.AudioDecoder?.outputs ?? 0,
    loud: s.audio.reduce((n, a) => n + a.loudWindows, 0),
    says: s.peerVideo.join(","),
    states: s.peerStates.join(","),
    tracks: s.peerTracks.join(","),
    trackState: s.peers.map((p) => p.trackState).join(","),
    streams: s.streams,
    sessions: await sessions(page),
  };
};

try {
  const owner = await r.open("owner", ownerKind, [...(CODEC_SWITCH ? [CODECS] : []), OBSERVE, DIAL(0, false), DEVICES, SESSIONS]);
  const link = await r.ownerReady(owner);
  const guest = await r.open("guest", guestKind, [OBSERVE, SESSIONS]);
  // Everything either page writes to its console, numbers masked: the reader's and the library's own lines.
  const lines = (r.out.lines = []);
  const t0 = Date.now();
  for (const [who, page] of [["owner", owner], ["guest", guest]])
    page.on("console", (m) => {
      if (lines.length >= 400) return;
      // A stream's reset code is kept: it says who ended the stream and why, and is no secret.
      const text = maskNumbers(opaque(r.redact(m.text())).replace(/(remote error: )(\d+)/g, (_, a, n) => `${a}code${[...n].map((d) => "abcdefghij"[d]).join("")}`)).slice(0, 300);
      const seen = lines.find((l) => l.who === who && l.text === text);
      if (seen) (seen.count++, (seen.last = Date.now() - t0));
      else lines.push({ at: Date.now() - t0, who, type: m.type(), text, count: 1 });
    });

  await owner.click("#join");
  await until(() => attr(owner, "#app", "data-state"), (s) => s === "connected", 30000);
  if ((await r.guestJoin(guest, link)) !== "connected") throw new Error("the guest did not connect");
  const seen = await until(() => guestGot(guest), (g) => g.paints > 2 && g.loud > 0, 30000, 500);
  step("guest: sees and hears the owner before anything is switched off", seen);
  checks.mediaBeforeSwitchingOff = seen.paints > 2 && seen.loud > 0;

  await owner.click("#toggle-camera");
  await owner.click("#toggle-mic");
  await sleep(2500);
  await guestGot(guest);
  step("owner: both switched off in the call", await ownerSays(owner));
  if (RECONNECT) {
    await owner.evaluate(() => {
      const b = document.querySelector("#reconnect");
      b.click();
      b.click();
    });
    await until(() => owner.evaluate(() => globalThis[Symbol.for("mjolnir.dials")].ready), (n) => n >= 2, 30000);
    await until(() => attr(owner, "#app", "data-state"), (s) => s === "connected", 30000);
    step("owner: reconnected", await ownerSays(owner));
  }
  step("guest: as the owner reconnected", await guestGot(guest));

  const series = [];
  const watch = async (label, seconds, stop) => {
    const begin = Date.now();
    while (Date.now() - begin < seconds * 1000) {
      await sleep(500);
      const s = { at: Date.now() - t0, phase: label, guest: await guestGot(guest), owner: await ownerSays(owner) };
      series.push(s);
      if (stop?.(s)) return true;
    }
    return false;
  };
  await watch("off", OFF_SECONDS);
  const offEnd = series.at(-1);
  step(`${OFF_SECONDS} s off after Reconnect`, { guest: offEnd.guest, ownerSessions: offEnd.owner.sessions });
  checks.nothingArrivedWhileOff = series.every((s) => s.guest.loud === 0) && offEnd.guest.videoDecoded === series[0].guest.videoDecoded;

  if (CODEC_SWITCH) await owner.evaluate(() => void (globalThis[Symbol.for("mjolnir.codecs")].allow = /^avc1\.(4D|64)/i));
  await owner.click("#toggle-camera");
  await owner.click("#toggle-mic");
  const on0 = await guestGot(guest);
  const onAt = Date.now() - t0;
  let loud = 0;
  let firstPaint, firstLoud, firstAudioFrame;
  const arrived = await watch("on", ON_SECONDS, (s) => {
    loud += s.guest.loud;
    if (firstPaint === undefined && s.guest.paints > on0.paints) firstPaint = s.at - onAt;
    if (firstLoud === undefined && s.guest.loud > 0) firstLoud = s.at - onAt;
    if (firstAudioFrame === undefined && s.guest.audioDecoded > on0.audioDecoded) firstAudioFrame = s.at - onAt;
    return s.guest.paints - on0.paints >= 3 && /peer_video_playing/.test(s.guest.says) && loud > 0;
  });
  const end = series.at(-1);
  const after = end.owner;
  step("switched on again: the guest", { arrived, firstPaintMs: firstPaint, firstAudioFrameMs: firstAudioFrame, firstLoudMs: firstLoud, paints: end.guest.paints - on0.paints, videoFrames: end.guest.videoFrames - on0.videoFrames, audioDecoded: end.guest.audioDecoded - on0.audioDecoded, loudWindows: loud, says: end.guest.says, states: end.guest.states, tracks: end.guest.tracks, trackState: end.guest.trackState, sessions: end.guest.sessions });
  step("switched on again: the owner", after);
  checks.ownerSaysBothLive = after.camera.code === "video_live" && after.microphone.code === "audio_live" && after.camera.pressed === "true" && after.microphone.pressed === "true";
  checks.cameraArrivesWhenSwitchedOn = end.guest.paints - on0.paints >= 3 && /peer_video_playing/.test(end.guest.says);
  checks.microphoneHeardWhenSwitchedOn = loud > 0;
  // Where it stopped, when it did: the sender's new session carried groups out, the viewer's carried groups in.
  const ownerNew = after.sessions.filter((s) => s.ready > 0 && s.closed === null).at(-1);
  const guestOpen = end.guest.sessions.filter((s) => s.ready > 0 && s.closed === null).at(-1);
  const ownerAtOn = series.filter((s) => s.phase === "off").at(-1).owner.sessions;
  const guestAtOn = on0.sessions;
  r.out.where = {
    ownerSessions: after.sessions.length,
    ownerOldSessionClosedAfterMs: after.sessions[0]?.closed !== null && after.sessions[0]?.closeCalled !== null ? after.sessions[0].closed - after.sessions[0].closeCalled : null,
    relaySubscribedOnOwnersNewSession: ownerNew?.bidiIn ?? null,
    ownerSentGroupsOnNewSessionSinceOn: ownerNew ? ownerNew.uniOut - (ownerAtOn.at(-1)?.uniOut ?? 0) : null,
    guestReceivedGroupsSinceOn: guestOpen ? guestOpen.uniIn - (guestAtOn.at(-1)?.uniIn ?? 0) : null,
    guestSubscriptionsOpenedSinceOn: guestOpen ? guestOpen.bidiOut - (guestAtOn.at(-1)?.bidiOut ?? 0) : null,
  };
  // The viewer's reader: how often each track failed as the sender's old session went, and whether one was made to wait.
  const failed = lines.filter((l) => l.who === "guest" && /^call: remote .* track_failed /.test(l.text));
  r.out.where.viewerTrackFailures = Object.fromEntries(failed.map((l) => [`${/track=(\S+)/.exec(l.text)?.[1]} next=${/next=(\S+)/.exec(l.text)?.[1]}`, l.count]));
  r.out.where.viewerTrackMadeToWait = lines.filter((l) => l.who === "guest" && /track_refused .*reason=retry_wait/.test(l.text)).map((l) => /track=(\S+)/.exec(l.text)?.[1]);
  // With CODEC_SWITCH the case is only a test if the second camera really went out under a new name.
  if (CODEC_SWITCH) checks.secondCameraUnderANewName = /video\/\d/.test(end.guest.trackState);
  r.out.where.viewerStreamResets = [...new Set(lines.filter((l) => l.who === "guest" && /^subscribe error: /.test(l.text)).map((l) => /error=(.*)$/.exec(l.text)?.[1]))];
  step("where", r.out.where);
  r.out.series = series;
  await guest.click("#leave").catch(() => {});
  await owner.click("#leave").catch(() => {});
} catch (e) {
  r.fail(e);
} finally {
  await r.close();
}
process.exit(r.finish(`reconnect-on-${ownerKind}-owner.json`) ? 0 : 1);
