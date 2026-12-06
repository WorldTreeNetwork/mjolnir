// SPDX-License-Identifier: AGPL-3.0-or-later
// C3 finite browser acceptance of the BUILT protected call page (amendment §1, §3, §5).
// Framework-local: disposable harness relay (moq 4a6f522 + Mjolnir decider), serve-built.mjs with
// the shared header policy, system Chromium via Playwright. Media is SYNTHETIC (Chromium fake
// devices); no physical camera, phone or network-path claim. Observation is DOM-only
// (data-state/data-code/data-codec/data-frames), request logs and storage APIs: the page exposes
// no window diagnostics.
//
//   node c3-accept.mjs <rundir>    (rundir holds relay.txt, relay.pem, private.json from `harness relay`)
// Env: HARNESS (harness binary), PAGE_URL (serve-built origin, e.g. http://127.0.0.1:18131),
//      PW (dir with node_modules/playwright), CHROMIUM_BIN.
// Trust: the product page pins nothing; the disposable relay's self-signed key is trusted ONLY via
// --ignore-certificate-errors-spki-list=<that key> + --webtransport-developer-mode, labelled BYPASS (as C2).
import fs from "node:fs";
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";
const { chromium } = await import(`${process.env.PW || "/tmp/mjolnir-hang-pw"}/node_modules/playwright/index.mjs`);

const dir = process.argv[2];
const PAGE = process.env.PAGE_URL || "http://127.0.0.1:18131";
const HARNESS = process.env.HARNESS;
const relayAddr = fs.readFileSync(`${dir}/relay.txt`, "utf8").trim();
const cert = new crypto.X509Certificate(fs.readFileSync(`${dir}/relay.pem`));
const spki = crypto.createHash("sha256").update(cert.publicKey.export({ type: "spki", format: "der" })).digest("base64");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const results = [];
const secrets = new Set(); // every token/key the run handles, for the leak scan
const record = (name, ok, detail = {}) => {
  results.push({ name, ok, ...detail });
  console.log(`${ok ? "PASS" : "FAIL"} ${name} ${JSON.stringify(detail).slice(0, 300)}`);
};

function mintJson(room, label, seconds = 900) {
  const token = execFileSync(HARNESS, ["mint", dir, room, label, String(seconds)], { encoding: "utf8" }).trim();
  secrets.add(token);
  const owner = JSON.parse(Buffer.from(token.split(".")[1], "base64url")).root.split("/")[1];
  // FIXTURE of the actual `mj relay token --json` OUTER response shape (lib/mjolnir/relay/mint.ex),
  // wrapping a harness-signed token; relay_host is deliberately hostile to prove it is ignored.
  return JSON.stringify({ token, expires: Math.floor(Date.now() / 1000) + seconds, root: `t/${owner}/${room}`, publish: `${label}/**`, subscribe: "**", relay_host: "evil.example.test:443", kind: "protected" });
}

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM_BIN || "/usr/bin/chromium",
  args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required", `--ignore-certificate-errors-spki-list=${spki}`, "--webtransport-developer-mode", "--host-resolver-rules=MAP localhost 127.0.0.1", "--auto-select-desktop-capture-source=Entire screen"],
});
const requests = [];
async function openPage(name, init) {
  const ctx = await browser.newContext({ permissions: ["camera", "microphone"] });
  if (init) await ctx.addInitScript(init);
  const page = await ctx.newPage();
  page.on("request", (r) => requests.push({ who: name, url: r.url(), method: r.method(), body: r.postData() ?? "" }));
  page.on("websocket", (ws) => requests.push({ who: name, url: ws.url(), method: "WEBSOCKET", body: "" }));
  page.on("console", (m) => {
    let t = m.text();
    for (const s of secrets) t = t.replaceAll(s, "[SECRET]");
    if (/error|warn/i.test(m.type())) console.log(`  ${name} console.${m.type()}: ${t.slice(0, 240)}`);
  });
  page.on("pageerror", (e) => console.log(`  ${name} PAGEERROR ${String(e).slice(0, 240)}`));
  return { ctx, page };
}
const attr = (page, sel, a) => page.locator(sel).first().getAttribute(a, { timeout: 2000 }).catch(() => null);
async function waitAttr(page, sel, a, pred, ms) {
  const end = Date.now() + ms;
  let v = null;
  while (Date.now() < end) {
    v = await attr(page, sel, a);
    if (v !== null && pred(v)) return v;
    await sleep(250);
  }
  return v;
}
const state = (page) => attr(page, "#app", "data-state");
const statusCode = (page) => attr(page, "#status", "data-code");

const out = { browser: browser.version(), trust: "BYPASS (not certificate validation): webtransport-developer-mode + spki-flag for the disposable relay key only; the product page pins nothing", media: "synthetic (Chromium fake devices)", relay: relayAddr, page: PAGE };
try {
  // ---- 1. Owner: no fragment → invite_needed; start call; bad paste; own admission ----
  const host = await openPage("host");
  await host.page.goto(`${PAGE}/call`);
  record("owner page loads to invite_needed", (await waitAttr(host.page, "#app", "data-state", (v) => v === "invite_needed", 15000)) === "invite_needed");
  await host.page.click("#start-call");
  const ownerCmd = (await host.page.textContent("#owner-mint-cmd")).trim();
  const [, , , room, hostLabel] = ownerCmd.split(/\s+/);
  record("owner start-call shows the CLI handoff", /^mj relay token [A-Za-z0-9_-]+ host-[A-Za-z0-9_-]+ --json$/.test(ownerCmd), { ownerCmd: ownerCmd.replace(room, "<room>") });
  await host.page.fill("#owner-mint-paste", "not json SENTINEL-NOT-A-TOKEN");
  await host.page.click("#owner-mint-accept");
  record("owner bad paste → secret-free mint_paste_invalid; input cleared", (await statusCode(host.page)) === "mint_paste_invalid" && (await host.page.inputValue("#owner-mint-paste")) === "");
  await host.page.fill("#owner-mint-paste", mintJson(room, hostLabel));
  await host.page.click("#owner-mint-accept");
  record("owner admission accepted → owner_ready", (await waitAttr(host.page, "#app", "data-state", (v) => v === "owner_ready", 5000)) === "owner_ready");

  // ---- 2. Guest invite composed in the page ----
  const guestCmd = (await host.page.textContent("#guest-mint-cmd")).trim();
  const guestLabel = guestCmd.split(/\s+/)[4];
  await host.page.fill("#guest-mint-paste", mintJson(room, guestLabel));
  await host.page.click("#guest-invite-make");
  const invite = await host.page.inputValue("#guest-invite-out");
  const k = /[#&]k=([A-Za-z0-9_-]{43})/.exec(invite)?.[1];
  if (k) secrets.add(k);
  record("guest invite composed on the call origin with the guest label", invite.startsWith(`${PAGE}/call#v=1&p=moq-e2ee-01-wip&kid=1&k=`) && invite.includes(`label=${guestLabel}`) && !invite.includes("evil.example"));

  // ---- 3. Owner joins: H.264 camera live, audio live ----
  await host.page.click("#join");
  record("owner connects through the configured relay", (await waitAttr(host.page, "#app", "data-state", (v) => v === "connected" || v === "reconnect_failed", 20000)) === "connected", { state: await state(host.page) });
  const hostVideo = await waitAttr(host.page, "#video-state", "data-code", (v) => v === "video_live" || !["video_idle", "video_starting"].includes(v), 25000);
  const hostCodec = await attr(host.page, "#video-state", "data-codec");
  record("owner camera live with an emitted avc1 catalog codec", hostVideo === "video_live" && /^avc1\./.test(hostCodec ?? ""), { code: hostVideo, codec: hostCodec });
  const hostAudio = await waitAttr(host.page, "#audio-state", "data-code", (v) => v !== "audio_idle", 15000);
  record("owner microphone live (independent capture)", hostAudio === "audio_live", { code: hostAudio });

  // ---- 4. Guest navigates the invite: immediate scrub, join, media both ways ----
  const guest = await openPage("guest");
  await guest.page.goto(invite);
  const scrubbedUrl = guest.page.url();
  record("guest URL scrubbed to the canonical /call (no fragment, no query)", scrubbedUrl === `${PAGE}/call`, { url: scrubbedUrl.replace(k ?? "∅", "[K]") });
  record("guest invite accepted → guest_ready with a countdown", (await waitAttr(guest.page, "#app", "data-state", (v) => v === "guest_ready", 10000)) === "guest_ready" && Number(await attr(guest.page, "#deadline", "data-deadline")) > Date.now() / 1000);
  await guest.page.click("#join");
  record("guest connects", (await waitAttr(guest.page, "#app", "data-state", (v) => v === "connected" || v === "reconnect_failed", 20000)) === "connected");
  const gFrames = await waitAttr(guest.page, `#peers li[data-label="${hostLabel}"]`, "data-frames", (v) => Number(v) > 10, 40000);
  const gCodec = await attr(guest.page, `#peers li[data-label="${hostLabel}"]`, "data-codec");
  record("guest decodes the owner's E2EE H.264 video", Number(gFrames) > 10 && /^avc1\./.test(gCodec ?? ""), { frames: gFrames, codec: gCodec });
  const hFrames = await waitAttr(host.page, `#peers li[data-label="${guestLabel}"]`, "data-frames", (v) => Number(v) > 10, 40000);
  const hCodec = await attr(host.page, `#peers li[data-label="${guestLabel}"]`, "data-codec");
  record("owner decodes the guest's E2EE H.264 video", Number(hFrames) > 10 && /^avc1\./.test(hCodec ?? ""), { frames: hFrames, codec: hCodec });

  // ---- 5. Screen share uses the same H.264 encoder factory ----
  await host.page.click("#toggle-screen");
  const scr = await waitAttr(host.page, "#screen-state", "data-code", (v) => !["video_idle", "video_starting", ""].includes(v), 20000);
  const scrCodec = await attr(host.page, "#screen-state", "data-codec");
  record("screen share: H.264 live, or an explicit non-codec capture state (synthetic, headless)", (scr === "video_live" && /^avc1\./.test(scrCodec ?? "")) || ["video_permission_denied", "video_no_device", "video_api_missing"].includes(scr), { code: scr, codec: scrCodec });

  // ---- 6. Storage is empty; no secret in any request; WebSocket never used ----
  for (const [who, p] of [["host", host.page], ["guest", guest.page]]) {
    const st = await p.evaluate(async () => ({ ls: localStorage.length, ss: sessionStorage.length, idb: (await indexedDB.databases?.())?.length ?? 0, caches: (await caches.keys()).length, sw: (await navigator.serviceWorker?.getRegistrations?.())?.length ?? 0 }));
    record(`${who}: no application storage after join`, st.ls === 0 && st.ss === 0 && st.idb === 0 && st.caches === 0 && st.sw === 0, st);
  }
  const scan = (list) => list.filter((r) => [...secrets].some((s) => r.url.includes(s) || r.body.includes(s)));
  record("no request (page origin) carries a key or token; WebTransport admission is outside this log", scan(requests).length === 0 && requests.every((r) => r.url.startsWith(PAGE)), { requests: requests.length, offenders: scan(requests).map((r) => r.url.slice(0, 60)) });
  record("no WebSocket was opened", requests.every((r) => r.method !== "WEBSOCKET"));
  // Positive control: a deliberate leak through the same capture must be detected by the same scan.
  // fetch() to the page origin is outside connect-src, so CSP blocks it before any request exists
  // (recorded as an observation); an <img> (img-src 'self') does leave, and must be caught.
  const before = requests.length;
  const fetchBlocked = await guest.page.evaluate((s) => fetch(`/call?leak=${s}`).then(() => false, () => true), k);
  await guest.page.evaluate((s) => { const i = document.createElement("img"); i.src = `/call?leak=${s}`; document.body.append(i); }, k);
  await sleep(800);
  record("observation: CSP connect-src blocks a same-origin fetch leak", fetchBlocked === true);
  record("positive control: a deliberate key leak (img request) is detected by the scan", scan(requests.slice(before)).length >= 1);

  // ---- 7. Leave, reload → invite_needed ----
  await guest.page.click("#leave");
  record("guest leave → left, back to invite entry", (await waitAttr(guest.page, "#app", "data-state", (v) => v === "left", 10000)) === "left");
  await guest.page.reload();
  record("guest reload → invite_needed (nothing persisted)", (await waitAttr(guest.page, "#app", "data-state", (v) => v === "invite_needed", 10000)) === "invite_needed");

  // ---- 8. Malformed and unknown-field invites are scrubbed, never parsed into a call ----
  for (const [name, frag] of [
    ["malformed", "v=1&p=moq-e2ee-01-wip&kid=1&k=SENTINELMALFORMEDKEY"],
    ["unknown field", invite.split("#")[1] + "&relay=https://evil.example.test:443"],
  ]) {
    const p = await openPage(`mal-${name}`);
    const n = requests.length;
    await p.page.goto(`${PAGE}/call#${frag}`);
    const s = await waitAttr(p.page, "#app", "data-state", (v) => v === "invite_invalid", 10000);
    record(`${name} invite → URL scrubbed, invite_invalid, no join`, p.page.url() === `${PAGE}/call` && s === "invite_invalid" && !requests.slice(n).some((r) => r.url.includes("SENTINEL") || r.url.includes("evil.example")), { state: s });
    await p.ctx.close();
  }

  // ---- 9. Explicit codec evidence vs timeout; independent audio (synthetic capability stubs) ----
  async function soloOwner(name, init) {
    const o = await openPage(name, init);
    await o.page.goto(`${PAGE}/call`);
    await waitAttr(o.page, "#app", "data-state", (v) => v === "invite_needed", 10000);
    await o.page.click("#start-call");
    const c = (await o.page.textContent("#owner-mint-cmd")).trim().split(/\s+/);
    await o.page.fill("#owner-mint-paste", mintJson(c[3], c[4]));
    await o.page.click("#owner-mint-accept");
    await o.page.click("#join");
    return o;
  }
  // (a) every avc1 candidate refused by the capability API → explicit video_codec_unsupported, audio live.
  const noH264 = `(() => { const o = VideoEncoder.isConfigSupported.bind(VideoEncoder); VideoEncoder.isConfigSupported = async (c) => String(c.codec).startsWith("avc1") ? { supported: false, config: c } : o(c); })();`;
  const u = await soloOwner("no-h264", noH264);
  const uv = await waitAttr(u.page, "#video-state", "data-code", (v) => !["video_idle", "video_starting"].includes(v), 20000);
  const ua = await waitAttr(u.page, "#audio-state", "data-code", (v) => v !== "audio_idle", 15000);
  record("no avc1 support → video_codec_unsupported (explicit evidence), audio still live, no VP9 fallback", uv === "video_codec_unsupported" && ua === "audio_live" && (await attr(u.page, "#video-state", "data-codec")) === null, { video: uv, audio: ua });
  await u.ctx.close();
  // (b) capability probe never answers → only video_unavailable/startup_timeout after 10 s.
  const hang = `(() => { VideoEncoder.isConfigSupported = () => new Promise(() => {}); })();`;
  const t = await soloOwner("probe-hangs", hang);
  const t0 = Date.now();
  const tv = await waitAttr(t.page, "#video-state", "data-code", (v) => !["video_idle", "video_starting"].includes(v), 25000);
  const tText = await t.page.textContent("#video-state");
  record("no output → video_unavailable after the 10 s bound, never codec_unsupported", tv === "video_unavailable" && Date.now() - t0 >= 9000 && /10 seconds/.test(tText), { video: tv, waitedMs: Date.now() - t0 });
  await t.ctx.close();
  // (c) no AudioEncoder → audio_api_missing, video live (partial availability).
  const a = await soloOwner("no-audio-encoder", `delete globalThis.AudioEncoder;`);
  const av = await waitAttr(a.page, "#video-state", "data-code", (v) => !["video_idle", "video_starting"].includes(v), 25000);
  const aa = await waitAttr(a.page, "#audio-state", "data-code", (v) => v !== "audio_idle", 10000);
  record("no AudioEncoder → audio_api_missing while H.264 video is live", aa === "audio_api_missing" && av === "video_live", { video: av, audio: aa });
  await a.ctx.close();
  // (d) camera denied, microphone allowed → video_permission_denied, audio live.
  const deny = `(() => { const g = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices); navigator.mediaDevices.getUserMedia = (c) => c && c.video ? Promise.reject(new DOMException("denied", "NotAllowedError")) : g(c); })();`;
  const d = await soloOwner("camera-denied", deny);
  const dv = await waitAttr(d.page, "#video-state", "data-code", (v) => !["video_idle", "video_starting"].includes(v), 15000);
  const da = await waitAttr(d.page, "#audio-state", "data-code", (v) => v !== "audio_idle", 15000);
  record("camera NotAllowedError → video_permission_denied while audio is live", dv === "video_permission_denied" && da === "audio_live", { video: dv, audio: da });
  await d.ctx.close();

  await host.page.click("#leave");
  record("owner leave → left", (await waitAttr(host.page, "#app", "data-state", (v) => v === "left", 10000)) === "left");
} catch (e) {
  record("driver completed without exception", false, { error: String(e).slice(0, 300) });
} finally {
  await browser.close();
}
const failed = results.filter((r) => !r.ok);
out.results = results;
out.summary = { pass: results.length - failed.length, fail: failed.length };
let json = JSON.stringify(out, null, 1);
for (const s of secrets) json = json.replaceAll(s, "[SECRET]");
fs.writeFileSync(`${dir}/c3-accept.json`, json);
console.log(`SUMMARY pass=${out.summary.pass} fail=${out.summary.fail}`);
process.exit(failed.length ? 1 : 0);
