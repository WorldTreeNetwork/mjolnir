// SPDX-License-Identifier: AGPL-3.0-or-later
// Test-only (node --import): runs the R1 driver's clock 25 times faster, so its real, unshortened
// waits and observation windows can be exercised without a seam in the driver.
const SPEED = 25;
const realNow = Date.now;
const start = realNow();
Date.now = () => start + (realNow() - start) * SPEED;
const realTimeout = globalThis.setTimeout;
globalThis.setTimeout = (fn, ms = 0, ...args) => realTimeout(fn, ms / SPEED, ...args);
const realInterval = globalThis.setInterval;
globalThis.setInterval = (fn, ms = 0, ...args) => realInterval(fn, ms / SPEED, ...args);
