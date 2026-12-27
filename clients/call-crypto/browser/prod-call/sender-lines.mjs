// SPDX-License-Identifier: AGPL-3.0-or-later
// The sender's own lines say what is true of the device each one is about (review 2026-12-27 of
// the repair, P1 "Sender and retry messages can contradict a working call"). One person, one short
// call, synthetic media. Acts only as a client, like drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node sender-lines.mjs <brave|firefox> <out dir>
//
// The person joins with the camera on, then presses "Share screen" and the browser refuses it
// (`getDisplayMedia` rejects with NotAllowedError, as a denied prompt or a closed picker does).
// The review saw "Camera permission was denied." beside "Camera live (H.264).".
// Expected: the camera's line still says live; the screen share's line says the screen share was
// not allowed and does not speak of the camera; the button is back to off.
// Then the camera is switched off: its line says it is off, not that it is muted.
import { attr, run, textOf, until } from "./lib.mjs";

const [kind, outDir] = process.argv.slice(2);
if (!outDir) throw new Error("usage: sender-lines.mjs <brave|firefox> <out dir>");

/** Every screen capture is refused, and counted. */
const REFUSE_SCREEN = `(() => {
  const F = (globalThis[Symbol.for("mjolnir.screen")] = { asked: 0 });
  const refuse = () => { F.asked++; return Promise.reject(new DOMException("refused by the test", "NotAllowedError")); };
  if (navigator.mediaDevices) navigator.mediaDevices.getDisplayMedia = refuse;
})();`;

const r = await run("sender-lines", outDir, { browser: kind });
const { checks, step } = r;
const lines = async (page) => ({
  camera: { code: await attr(page, "#video-state", "data-code"), text: await textOf(page, "#video-state"), pressed: await attr(page, "#toggle-camera", "aria-pressed") },
  screen: { code: await attr(page, "#screen-state", "data-code"), text: await textOf(page, "#screen-state"), pressed: await attr(page, "#toggle-screen", "aria-pressed") },
  status: await attr(page, "#status", "data-code"),
});
try {
  const page = await r.open("owner", kind, [REFUSE_SCREEN]);
  await r.ownerReady(page, { invite: false });
  await page.click("#join");
  await until(() => attr(page, "#video-state", "data-code"), (c) => c === "video_live", 40000);
  step("joined, camera live", await lines(page));

  await page.click("#toggle-screen");
  await until(() => attr(page, "#screen-state", "data-code"), (c) => c === "video_permission_denied", 15000);
  const denied = await lines(page);
  denied.asked = await page.evaluate(() => globalThis[Symbol.for("mjolnir.screen")].asked);
  step("screen share refused by the browser", denied);
  checks.screenCaptureWasAskedOnce = denied.asked === 1;
  checks.cameraLineStillSaysLive = denied.camera.code === "video_live" && /camera live/i.test(denied.camera.text ?? "");
  checks.screenLineHasTheRefusal = denied.screen.code === "video_permission_denied";
  checks.screenLineDoesNotSpeakOfTheCamera = !/camera/i.test(denied.screen.text ?? "camera");
  checks.screenLineSpeaksOfTheScreen = /screen/i.test(denied.screen.text ?? "");
  checks.screenButtonIsOff = denied.screen.pressed === "false";

  await page.click("#toggle-camera");
  await until(() => attr(page, "#video-state", "data-code"), (c) => c === "video_disabled", 15000);
  const off = await lines(page);
  step("camera switched off", off);
  checks.cameraOffSaysOff = off.camera.code === "video_disabled" && /off/i.test(off.camera.text ?? "") && !/muted/i.test(off.camera.text ?? "muted");
  checks.screenLineUnchangedByTheCamera = off.screen.text === denied.screen.text;
} catch (e) {
  r.fail(e);
} finally {
  await r.close();
}
process.exit(r.finish(`sender-lines-${kind}.json`) ? 0 : 1);
