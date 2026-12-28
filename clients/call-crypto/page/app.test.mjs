// SPDX-License-Identifier: AGPL-3.0-or-later
// The page's own wiring, from a press to the browser's device request and back to the words on
// the line and the button (mjolnir-hqdn.8). page/app.ts, page/call-session.ts, page/ports.ts,
// page/copy.ts and call/* are the real ones; the document is support/page-dom.mjs and what the
// pinned packages provide is support/page-platform.mjs. node --test only: Bun has no
// module.registerHooks.
import { afterEach, test } from "node:test";
import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { installDom } from "../support/page-dom.mjs";
import { OPAQUE, epochOf, made } from "../support/page-platform.mjs";

const PLATFORM = new URL("../support/page-platform.mjs", import.meta.url).href;
const REPLACED = ["@moq/net", "@moq/e2ee", "@moq/publish", "@moq/watch", "../bridge.ts", "./video-player.ts", "./encoder-gate.ts"];
registerHooks({
  resolve: (specifier, context, next) =>
    context.parentURL?.endsWith("/page/call-session.ts") && REPLACED.includes(specifier) ? { url: PLATFORM, shortCircuit: true } : next(specifier, context),
});

installDom({ name: "mjolnir-call-relays", content: "https://relay.example:443" });
globalThis.isSecureContext = true;
for (const name of ["VideoEncoder", "VideoDecoder", "AudioEncoder", "AudioDecoder", "AudioWorkletNode", "WebTransport"]) globalThis[name] ??= class {};

/** The browser's devices: every request with its exact constraints, answered when the test says or at once. */
const devices = { asked: [], tracks: [], hold: false, held: [] };
class Track {
  constructor(kind, from) { this.kind = kind; this.from = from; this.stops = 0; this.muted = false; devices.tracks.push(this); }
  stop() { this.stops++; }
  addEventListener() {}
  removeEventListener() {}
}
const request = (from) => (constraints) => {
  devices.asked.push([from, constraints]);
  const tracks = [...(constraints.video ? [new Track("video", from)] : []), ...(constraints.audio ? [new Track("audio", from)] : [])];
  const stream = { getAudioTracks: () => tracks.filter((t) => t.kind === "audio"), getVideoTracks: () => tracks.filter((t) => t.kind === "video") };
  return devices.hold ? new Promise((r) => devices.held.push(() => r(stream))) : Promise.resolve(stream);
};
Object.defineProperty(globalThis, "navigator", { configurable: true, value: { mediaDevices: { getUserMedia: request("user"), getDisplayMedia: request("display") } } });

/** The page's console lines. None is expected but the ones a test names. */
const warned = [];
console.warn = (line) => void warned.push(String(line));

const { start } = await import("./app.ts");

const CAMERA = ["user", { video: true, audio: false }];
const MICROPHONE = ["user", { audio: true, video: false }];
const SCREEN = ["display", { video: true, audio: false }];
const byName = (a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b));
const turns = async (n = 12) => { for (let i = 0; i < n; i++) await new Promise((r) => setImmediate(r)); };
/** The requests since the last look, in any order: camera and microphone are asked for in one turn. */
const asked = () => devices.asked.splice(0).sort(byName);
const live = (from, kind) => devices.tracks.filter((t) => t.from === from && t.kind === kind && t.stops === 0).length;
const holding = () => ({ camera: live("user", "video"), microphone: live("user", "audio"), screen: live("display", "video") });

const OWNER = "1".repeat(32); // base58 of 32 zero bytes
const owners = { root: "", token: (n) => `aaaa.bbbb${n}.cccc` };
/** The page of the test that is running. */
let current;
/** Ends its call, also when it failed there: a call's timers would keep the process up and the failure unnamed. */
afterEach(async () => {
  for (const grant of devices.held.splice(0)) grant();
  current?.querySelector("#leave")?.click();
  current = undefined;
  await turns();
});
/** The page as the host has it on pressing Join. */
async function page() {
  devices.asked.length = devices.tracks.length = devices.held.length = 0;
  devices.hold = false;
  made.dials.length = made.inputs.length = made.encoders.length = made.decryptors.length = 0;
  made.failDials = 0;
  warned.length = 0;
  const root = (current = document.createElement("main"));
  await start(root, { kind: "invite_needed" });
  const $ = (id) => {
    const e = root.querySelector(`#${id}`);
    assert.ok(e, `the page has #${id}`);
    return e;
  };
  const press = async (id) => { $(id).click(); await turns(); };
  await press("start-call");
  const [, room, label] = /mj relay token (\S+) (\S+)/.exec($("owner-mint-cmd").textContent);
  const mint = (n, over = {}) => JSON.stringify({ token: owners.token(n), expires: Math.floor(Date.now() / 1000) + 3600 + n, root: `t/${OWNER}/${room}`, publish: `${label}/**`, kind: "protected", ...over });
  $("owner-mint-paste").value = mint(0);
  await press("owner-mint-accept");
  const LINES = { camera: ["video-state", "toggle-camera"], microphone: ["audio-state", "toggle-mic"], screen: ["screen-state", "toggle-screen"] };
  /** One device as a person has it: the line, the button's words, whether it is pressed, and the phase on both. */
  const shows = (kind) => {
    const [line, button] = LINES[kind].map($);
    assert.equal(line.dataset.phase, button.dataset.phase, `${kind}: the line and the button are of one phase`);
    return [line.textContent, button.textContent, button.getAttribute("aria-pressed"), line.dataset.phase];
  };
  return { root, $, press, mint, shows, all: () => ({ camera: shows("camera"), microphone: shows("microphone"), screen: shows("screen") }) };
}
const LIVE = {
  camera: ["Camera live (H.264).", "Camera: live", "true", "live"],
  microphone: ["Microphone live.", "Microphone: live", "true", "live"],
  screen: ["Sharing your screen (H.264).", "Screen share: live", "true", "live"],
};
const OFF = {
  camera: ["Camera off: you switched it off.", "Camera: off", "false", "off"],
  microphone: ["Microphone off: you switched it off.", "Microphone: off", "false", "off"],
  screen: ["", "Screen share: off", "false", "off"],
};
const STOPPED_SCREEN = ["Screen sharing stopped.", "Screen share: off", "false", "off"];

test("page: Join asks for the camera and the microphone, each in its own request and nothing else; every line and button says so while asking and when live", async () => {
  const p = await page();
  devices.hold = true;
  await p.press("join");
  assert.equal(p.root.dataset.state, "connected");
  assert.deepEqual(asked(), [CAMERA, MICROPHONE].sort(byName));
  assert.deepEqual(p.all(), {
    camera: ["Camera starting…", "Camera: starting…", "true", "starting"],
    microphone: ["Microphone starting…", "Microphone: starting…", "true", "starting"],
    screen: OFF.screen,
  });
  assert.equal(p.$("retry-video").disabled, false);
  for (const grant of devices.held.splice(0)) grant();
  await turns();
  assert.deepEqual(p.all(), { ...LIVE, screen: OFF.screen });
  assert.deepEqual(holding(), { camera: 1, microphone: 1, screen: 0 });
  await p.press("leave");
  assert.deepEqual(holding(), { camera: 0, microphone: 0, screen: 0 });
  assert.deepEqual(warned, []);
});

const BUTTON = { camera: "toggle-camera", microphone: "toggle-mic", screen: "toggle-screen" };
const ASKS = { camera: CAMERA, microphone: MICROPHONE, screen: SCREEN };
for (const kind of ["camera", "microphone", "screen"])
  test(`page: the ${kind} button switches the ${kind} and nothing else, and only its own line and button change`, async () => {
    const p = await page();
    await p.press("join");
    asked();
    const start = { ...LIVE, screen: OFF.screen };
    const held = { camera: 1, microphone: 1, screen: 0 };
    assert.deepEqual(p.all(), start);
    if (kind === "screen") {
      await p.press(BUTTON.screen);
      assert.deepEqual(asked(), [SCREEN]);
      assert.deepEqual(p.all(), LIVE);
      assert.deepEqual(holding(), { ...held, screen: 1 });
    }
    // Off: its track is stopped, the browser is asked for nothing.
    await p.press(BUTTON[kind]);
    assert.deepEqual(asked(), []);
    assert.deepEqual(p.all(), { ...start, [kind]: kind === "screen" ? STOPPED_SCREEN : OFF[kind] });
    assert.deepEqual(holding(), { ...held, [kind]: 0 });
    assert.equal(p.$("retry-video").disabled, kind === "camera", "Retry video is for a camera that is on");
    // On again, with the browser's prompt open for a while: starting, then live.
    devices.hold = true;
    await p.press(BUTTON[kind]);
    assert.deepEqual(asked(), [ASKS[kind]]);
    const [, button, pressed, phase] = p.shows(kind);
    assert.deepEqual([button, pressed, phase], [`${{ camera: "Camera", microphone: "Microphone", screen: "Screen share" }[kind]}: starting…`, "true", "starting"]);
    assert.equal(p.$("retry-video").disabled, false);
    for (const grant of devices.held.splice(0)) grant();
    await turns();
    assert.deepEqual(p.shows(kind), LIVE[kind]);
    assert.deepEqual(holding(), { ...held, [kind]: 1 });
    await p.press("leave");
  });

test("page: Retry video asks for the camera alone, and for nothing while the camera is off", async () => {
  const p = await page();
  await p.press("join");
  asked();
  await p.press("retry-video");
  assert.deepEqual(asked(), [CAMERA]);
  assert.deepEqual(holding(), { camera: 1, microphone: 1, screen: 0 });
  await p.press("toggle-camera");
  await p.press("retry-video");
  assert.deepEqual(asked(), []);
  assert.deepEqual(p.shows("camera"), OFF.camera);
  await p.press("leave");
});

test("page: Reconnect and a refreshed admission switch nothing on or off, whatever is on", async () => {
  for (const off of [["camera", "microphone"], ["camera"], ["microphone"], []]) {
    const p = await page();
    await p.press("join");
    for (const kind of off) await p.press(BUTTON[kind]);
    asked();
    const before = p.all();
    const held = holding();
    await p.press("reconnect");
    assert.equal(made.dials.length, 2, "Reconnect dialed");
    assert.deepEqual([asked(), p.all(), holding()], [[], before, held], `Reconnect with ${off} off`);
    p.$("refresh-paste").value = p.mint(1);
    await p.press("refresh-apply");
    assert.equal(p.$("status").dataset.code, "refresh_ok_owner");
    assert.deepEqual([asked(), p.all(), holding()], [[], before, held], `refreshed with ${off} off`);
    await p.press("reconnect");
    assert.ok(made.dials.at(-1).includes(owners.token(1)), "the refreshed token is what the next connection presents");
    assert.deepEqual([asked(), p.all(), holding()], [[], before, held]);
    await p.press("leave");
  }
});

test("page: after a first dial that failed, what was switched off before Reconnect stays off and only the rest is asked for", async () => {
  for (const off of [["camera", "microphone"], ["camera"], ["microphone"], []]) {
    const p = await page();
    made.failDials = 1;
    await p.press("join");
    assert.equal(p.root.dataset.state, "reconnect_failed");
    assert.deepEqual(asked(), [], "nothing is asked for without a connection");
    assert.deepEqual(p.all(), {
      camera: ["Camera on, not started yet. It starts as soon as this device can send to the call.", "Camera: on, not started", "true", "waiting"],
      microphone: ["Microphone on, not started yet. It starts as soon as this device can send to the call.", "Microphone: on, not started", "true", "waiting"],
      screen: OFF.screen,
    });
    for (const kind of off) await p.press(BUTTON[kind]);
    await p.press("reconnect");
    assert.equal(p.root.dataset.state, "connected");
    assert.deepEqual(warned, ["call: relay connect failed"]);
    const on = ["camera", "microphone"].filter((k) => !off.includes(k));
    assert.deepEqual(asked(), on.map((k) => ASKS[k]).sort(byName));
    for (const kind of ["camera", "microphone"]) assert.deepEqual(p.shows(kind), on.includes(kind) ? LIVE[kind] : OFF[kind], `${off} off: ${kind}`);
    await p.press("leave");
  }
});

test("page: a second call in the same tab starts with the choices of a new page, not with the last call's", async () => {
  const first = await page();
  await first.press("join");
  await first.press("toggle-camera");
  await first.press("toggle-mic");
  await first.press("toggle-screen");
  await first.press("leave");
  const p = await page();
  await p.press("join");
  assert.deepEqual(asked(), [CAMERA, MICROPHONE].sort(byName));
  assert.deepEqual(p.all(), { ...LIVE, screen: OFF.screen });
  await p.press("leave");
});

// ---- a reader with no room for a new stream of a person (mjolnir-zyuz) ----
const LIMIT = {
  guest: "No room to follow more of this person right now. What is already playing continues, and this clears when there is room. Open a fresh invite to start again.",
  owner: "No room to follow more of this person right now. What is already playing continues, and this clears when there is room. Leaving ends your copy of this call.",
};
/** A guest's page on the Join screen. */
async function guestPage() {
  const p = await page();
  const secret = await crypto.subtle.importKey("raw", new Uint8Array(32), "HKDF", false, ["deriveBits"]);
  const credential = { secret, kid: 1, removedLabels: [], token: owners.token(0), root: `t/${OWNER}/room`, owner: OWNER, room: "room", label: "guest-1", exp: Math.floor(Date.now() / 1000) + 3600 };
  await start(p.root, { kind: "guest", credential });
  return p;
}
for (const role of ["guest", "owner"])
  test(`page: a reader that has had no room for a while is said of that person to the ${role}, for as long as it holds; nothing is rebuilt and nothing else changes`, async () => {
    const p = role === "guest" ? await guestPage() : await page();
    await p.press("join");
    for (const label of ["alice", "bob"]) made.inputs[0].push("present", `${label}/${OPAQUE}/${epochOf(900)}`);
    await turns();
    const reader = (label) => made.decryptors.find((d) => d.localPath === `mirror/${label}`);
    const line = (label) => p.root.querySelector("#peer-states").querySelector(`[data-label="${label}"]`);
    const sample = async () => { reader("alice").report({ kind: "track_reopened", track: "video" }); await turns(); };
    // One refusal is no exhaustion: a report of it alone says nothing.
    reader("alice").report({ kind: "probe_refused", epoch: epochOf(901), reason: "generation_limit", since: 0, refusals: 1, sustained: false });
    await turns();
    const before = [line("alice").textContent, line("bob").textContent];
    assert.ok(before[0].startsWith("alice: ") && !before[0].includes("No room to follow"));
    const readers = made.decryptors.length;
    const devicesBefore = p.all();
    asked();

    reader("alice").capacity = { sustained: true };
    await sample();
    assert.equal(line("alice").textContent, `${before[0]} · ${LIMIT[role]}`, "what else is said of the person stays");
    assert.equal(line("alice").dataset.limit, role === "guest" ? "peer_limit_guest" : "peer_limit_host");
    assert.equal(line("bob").textContent, before[1], "it is said of the person concerned only");
    // Neither time nor Reconnect takes it back, and no reader is built anew on the same key.
    await p.press("reconnect");
    await sample();
    assert.ok(line("alice").textContent.endsWith(LIMIT[role]));
    assert.equal(made.decryptors.length, readers);
    assert.equal(p.root.dataset.state, "connected");
    assert.deepEqual([asked(), p.all()], [[], devicesBefore]);

    // A stream the reader still held was accepted: there is room, and the line goes.
    reader("alice").capacity = { sustained: false };
    reader("alice").report({ kind: "capacity_restored", since: 0, refusals: 2 });
    await turns();
    assert.equal(line("alice").textContent, before[0]);
    assert.equal(line("alice").dataset.limit, "");

    // The way out is the person's own: Leave ends this session, and a guest's page then takes an invite.
    reader("alice").capacity = { sustained: true };
    await sample();
    await p.press("leave");
    assert.equal(p.root.dataset.state, "left");
    assert.ok(p.$("invite-paste"));
  });
