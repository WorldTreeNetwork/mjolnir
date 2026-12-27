// SPDX-License-Identifier: AGPL-3.0-or-later
// A call that was left is kept by nothing while an earlier call's device request is unanswered
// (bead mjolnir-hqdn.11; review 2026-12-27 of repair 4, P1, whose steps these are). One person's
// page, Brave only: the collector is asked through the DevTools protocol, which Playwright has for
// Chromium browsers alone. Acts only as a client, like drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node leave-retention.mjs <out dir>
//
//   CALLS   how many later calls are joined and left while the request is unanswered (default 4)
//
// Steps, all in one document, from one invite:
//   control  Join with the connection refused, camera and microphone switched off in the turn of
//            the Join press; Leave. Nothing is outstanding: the call's controls must be collected.
//   first    Join, connected; press Share; the browser's answer is held. Leave.
//   later    CALLS times: the same invite from the home view; Join, camera and microphone off in
//            the same turn, the connection refused, Share never pressed; Leave.
//   then     collect, three times: how many of the later calls' camera buttons are still reachable
//            WHILE the share request is unanswered. Refuse the request; collect; count again.
//
// The page keeps a call's controls reachable through the call's session (its event callbacks draw
// them), so a camera button that survives collection after Leave is a session that survived it:
// with its ports, and with the token callback that closes over the admission and the call key.
// Only weak references are kept by this driver, and only to those buttons.
import { attr, run, sleep, until } from "./lib.mjs";

const [outDir] = process.argv.slice(2);
if (!outDir) throw new Error("usage: leave-retention.mjs <out dir>");
const CALLS = Number(process.env.CALLS ?? 4);

/**
 * Before any page script. The share request is held until `answer(grant)`; a WebTransport
 * construction is refused while `refuse` is set; every device request is counted.
 */
const HOLD = `(() => {
  const H = (globalThis[Symbol.for("mjolnir.retention")] = { refuse: false, refused: 0, asked: { video: 0, audio: 0, screen: 0 }, pending: 0, buttons: [],
    answer(grant) { settle?.(grant); },
    // A weak reference to the camera button that is on the page now; never the button itself.
    keep() { const b = document.getElementById("toggle-camera"); if (b) H.buttons.push(new WeakRef(b)); return !!b; },
    alive(from) { return H.buttons.slice(from).filter((w) => w.deref() !== undefined).length; } });
  let settle;
  const N = globalThis.WebTransport;
  if (N) globalThis.WebTransport = new Proxy(N, { construct(t, args, nt) {
    if (H.refuse) { H.refused++; throw new DOMException("refused by the test", "NetworkError"); }
    return Reflect.construct(t, args, nt);
  } });
  const md = navigator.mediaDevices;
  if (!md) return;
  const gum = md.getUserMedia.bind(md);
  md.getUserMedia = (c) => { H.asked[c && c.audio ? "audio" : "video"]++; return gum(c); };
  md.getDisplayMedia = () => {
    H.asked.screen++;
    H.pending++;
    return new Promise((ok, no) => (settle = (grant) => {
      H.pending--;
      if (!grant) return no(new DOMException("refused by the test", "NotAllowedError"));
      const c = document.createElement("canvas");
      c.width = 320; c.height = 180;
      c.getContext("2d").fillRect(0, 0, 320, 180);
      ok(c.captureStream(5));
    }));
  };
})();`;

const r = await run("leave-retention", outDir, { browser: "brave", laterCalls: CALLS });
const { checks, step } = r;
try {
  // The owner's page only makes the invite: it never joins.
  const owner = await r.open("owner", "brave", []);
  const link = await r.ownerReady(owner);
  const page = await r.open("guest", "brave", [HOLD]);
  const cdp = await page.context().newCDPSession(page);
  // One named operation on the page's record per call: the page's policy allows no evaluated text.
  const H = (op, arg) =>
    page.evaluate(
      ([o, a]) => {
        const h = globalThis[Symbol.for("mjolnir.retention")];
        if (o === "refuse") return void (h.refuse = a);
        if (o === "keep") return h.keep();
        if (o === "alive") return h.alive(a);
        if (o === "pending") return h.pending;
        if (o === "asked") return { ...h.asked };
        if (o === "buttons") return h.buttons.length;
        if (o === "answer") return void h.answer(a);
        throw new Error("unknown operation");
      },
      [op, arg],
    );
  /** Three collections, a turn of the page between them; then how many buttons from `from` on are reachable. */
  const collected = async (from) => {
    for (let i = 0; i < 3; i++) {
      await cdp.send("HeapProfiler.collectGarbage");
      await sleep(150);
    }
    return H("alive", from);
  };
  const state = () => attr(page, "#app", "data-state");
  const home = () => page.waitForSelector("#invite-paste", { timeout: 10000 });
  /** A call that never connects and wants no device: Join, both off in the same turn, then Leave. */
  const failedCall = async () => {
    await H("refuse", true);
    await page.evaluate(() => ["join", "toggle-camera", "toggle-mic"].forEach((id) => document.getElementById(id).click()));
    if (!(await H("keep"))) throw new Error("no camera button after Join");
    await until(() => attr(page, "#status", "data-code"), (c) => c === "reconnect_failed", 20000);
    const said = { camera: await attr(page, "#video-state", "data-phase"), microphone: await attr(page, "#audio-state", "data-phase"), screen: await attr(page, "#screen-state", "data-phase") };
    await page.click("#leave");
    await home();
    return said;
  };
  const invite = async () => {
    await page.fill("#invite-paste", link);
    await page.click("#invite-join");
    await until(state, (s) => s === "guest_ready", 20000);
  };

  await page.goto(link);
  await until(state, (s) => s === "guest_ready", 20000);

  // ---- control: nothing outstanding ----
  await failedCall();
  const control = await collected(0);
  step("control: a failed call left with nothing outstanding", { buttonsStillReachable: control, of: 1 });
  checks.controlIsCollected = control === 0;

  // ---- the first call: a share request the browser does not answer ----
  await invite();
  await H("refuse", false);
  await page.click("#join");
  if ((await until(state, (s) => s === "connected", 30000)) !== "connected") throw new Error("the first call did not connect");
  await page.click("#toggle-screen");
  await until(() => H("pending"), (n) => n === 1, 10000, 50);
  step("first call: Share pressed, the browser has not answered", { screen: await attr(page, "#screen-state", "data-phase"), asked: await H("asked") });
  await page.click("#leave");
  await home();

  // ---- later calls, each left, while that request is unanswered ----
  const from = await H("buttons");
  const said = [];
  for (let i = 0; i < CALLS; i++) {
    await invite();
    said.push(await failedCall());
  }
  step(`${CALLS} later calls joined and left: what each said of its devices`, said);
  // The page is truthful meanwhile (mjolnir-hqdn.9): the share is still being asked for.
  checks.laterCallsSaidTheShareIsStillAskedFor = said.every((s) => s.screen === "stopping");
  const pendingStill = await H("pending");
  const whilePending = await collected(from);
  step("collected three times while the share request is unanswered", { buttonsStillReachable: whilePending, of: CALLS, requestStillUnanswered: pendingStill === 1 });
  checks.requestWasStillUnanswered = pendingStill === 1;
  checks.nothingOfALeftCallIsKeptWhileTheRequestIsUnanswered = whilePending === 0;

  // ---- the answer: refused ----
  const before = await H("asked");
  await H("answer", false);
  await sleep(500);
  const afterAnswer = await collected(from);
  const asked = await H("asked");
  step("the request refused, collected three times", { buttonsStillReachable: afterAnswer, of: CALLS, asked });
  checks.nothingIsKeptAfterTheAnswer = afterAnswer === 0;
  // No left call asks for anything when the answer comes.
  checks.noLeftCallAskedTheBrowser = asked.video === before.video && asked.audio === before.audio && asked.screen === 1;
  r.out.result = { control: `${control}/1`, whilePending: `${whilePending}/${CALLS}`, afterRefusal: `${afterAnswer}/${CALLS}` };
  step("result", r.out.result);
} catch (e) {
  r.fail(e);
} finally {
  await r.close();
}
process.exit(r.finish("leave-retention-brave.json") ? 0 : 1);
