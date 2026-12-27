// SPDX-License-Identifier: AGPL-3.0-or-later
// Reconnect after a first join that never connected (bead mjolnir-hqdn; review 2026-12-27, finding 4).
// One person, one short call, synthetic media. Acts only as a client, like drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node first-join.mjs <brave|firefox> <out dir>
//
// The browser's first FAIL (default 1) WebTransport sessions are refused before anything is sent:
// the constructor throws, as it does for a blocked address. Expected: the page says there is no
// connection and names the Reconnect button; nothing else dials on its own; pressing Reconnect
// dials again and the call connects, with the person's own camera published. Before the fix the
// button did nothing in this state and Leave was the only way out.
//
// What is counted (review of the repair, P2): not constructor attempts. The pinned library may
// open two sessions for one dial and keep one. So the driver counts, apart from each other,
//   the page's dials        a session begun while none was still opening (lib.mjs DIAL);
//   winning sessions        sessions that were established and are still open;
//   publisher starts        seen through what one start does once: one request for the camera,
//                           one for the microphone. The page has no other mark for it.
// Expected: one dial per press, one session left open, each device asked for once, and none of
// them asked for by the join that failed.
//
import { attr, DEVICES, DIAL, run, sleep, textOf, until } from "./lib.mjs";

const [kind, outDir] = process.argv.slice(2);
if (!["brave", "firefox"].includes(kind) || !outDir) throw new Error("usage: first-join.mjs <brave|firefox> <out dir>");
const FAIL = Number(process.env.FAIL ?? 1);

const r = await run("first-join", outDir, { person: kind, failedDials: FAIL });
const { checks, step } = r;
const counts = (page) =>
  page.evaluate(() => {
    const d = globalThis[Symbol.for("mjolnir.dials")];
    const v = globalThis[Symbol.for("mjolnir.devices")];
    return { dials: d.dials, refused: d.refused, hedges: d.hedges, established: d.ready, open: d.open(), asked: { video: v.asked.video, audio: v.asked.audio }, live: v.live() };
  });
const says = async (page) => ({ state: await attr(page, "#app", "data-state"), status: await attr(page, "#status", "data-code"), text: await textOf(page, "#status"), video: await attr(page, "#video-state", "data-code"), ...(await counts(page)) });

try {
  const page = await r.open("person", kind, [DIAL(FAIL, false), DEVICES]);
  await r.ownerReady(page, { invite: false });
  await page.click("#join");
  const first = await until(() => says(page), (x) => x.status === "reconnect_failed", 30000);
  step("first join", first);
  checks.saidNoConnection = first.status === "reconnect_failed" && /Reconnect/.test(first.text ?? "");
  checks.firstJoinWasOneDialAndRefused = first.dials === 1 && first.refused === 1 && first.established === 0 && first.open === 0;
  checks.failedJoinAskedForNoDevice = first.asked.video === 0 && first.asked.audio === 0;
  checks.reconnectOffered = await page.locator("#reconnect").isVisible();
  checks.leaveOffered = await page.locator("#leave").isVisible();
  // Nothing dials on its own while the person has not pressed anything.
  await sleep(4000);
  const idle = await says(page);
  step("4 s later, nothing pressed", idle);
  checks.noDialOnItsOwn = idle.dials === 1 && idle.established === 0 && idle.status === "reconnect_failed" && idle.asked.video === 0 && idle.asked.audio === 0;
  for (let i = 1; i < FAIL; i++) {
    await page.click("#reconnect");
    await sleep(1500);
  }
  await page.click("#reconnect");
  const pressed = Date.now();
  const second = await until(() => says(page), (x) => x.state === "connected" && x.video === "video_live", 30000);
  step("after Reconnect", { ...second, msToConnected: Date.now() - pressed });
  checks.connected = second.state === "connected";
  checks.publishing = second.video === "video_live";
  // The library's losing session is closed by now.
  await sleep(3000);
  const later = await says(page);
  step("3 s later", later);
  checks.onePageDialPerPress = later.dials === FAIL + 1;
  checks.atMostOneRacingSessionPerDial = later.hedges <= 1 && later.established >= 1 && later.established <= 1 + later.hedges;
  checks.oneSessionLeftOpen = later.open === 1;
  checks.onePublisherStart = later.asked.video === 1 && later.asked.audio === 1 && later.live.video === 1 && later.live.audio === 1;
  checks.stayedConnected = later.state === "connected" && later.video === "video_live";
  await page.click("#leave").catch(() => {});
} catch (e) {
  r.fail(e);
} finally {
  await r.close();
}
process.exit(r.finish(`first-join-${kind}.json`) ? 0 : 1);
