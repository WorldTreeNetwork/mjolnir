// Drive the C5 shared-vector page in each configured browser; every run must report the exact
// JSON sha256 (computed in-page), a secure context, 7/7 pinned tests and the bun expect count.
// Usage: node drive-vectors.mjs <url>   env: EXPECTED_SHA, EXPECTS (182), PW, CHROMIUM_BIN,
//   FF_PW + FF_BIN (Firefox; repeatable as FF2_PW + FF2_BIN).
const [url] = process.argv.slice(2);
const want = { sha: process.env.EXPECTED_SHA, expects: Number(process.env.EXPECTS || 182), tests: 7 };
const runs = [{ name: "chromium", pw: process.env.PW || "/tmp/mjolnir-hang-pw", type: "chromium", exe: process.env.CHROMIUM_BIN || "/usr/bin/chromium" }];
for (const k of ["FF", "FF2"]) if (process.env[`${k}_PW`]) runs.push({ name: "firefox", pw: process.env[`${k}_PW`], type: "firefox", exe: process.env[`${k}_BIN`] });
let ok = true;
for (const r of runs) {
  const pw = await import(`${r.pw}/node_modules/playwright/index.mjs`);
  const browser = await pw[r.type].launch({ executablePath: r.exe });
  const row = { browser: r.name, version: browser.version(), exe: r.exe };
  try {
    const page = await browser.newPage();
    page.on("pageerror", (e) => console.log(`${r.name}: PAGEERROR ${e}`));
    await page.goto(url);
    await page.waitForFunction(() => window.ready, null, { timeout: 60000 });
    Object.assign(row, await page.evaluate(() => window.runVectors()));
  } catch (e) {
    row.error = String(e?.stack ?? e);
  } finally {
    await browser.close();
  }
  const reasons = [];
  if (row.error || row.loadError) reasons.push("error");
  if (row.secure !== true) reasons.push("not a secure context");
  if (!Array.isArray(row.json) || row.json.length !== 1 || row.json[0].sha256 !== want.sha) reasons.push(`json sha ${JSON.stringify(row.json)}`);
  if (row.pass !== want.tests || row.fail !== 0) reasons.push(`tests ${row.pass}/${(row.tests || []).length}`);
  if (row.expects !== want.expects) reasons.push(`expects ${row.expects} != ${want.expects}`);
  if (process.env.EXPECT_NEGATIVE === "1") {
    // The altered staged JSON must be detected: wrong in-page sha AND exactly the group test failing.
    const failed = (row.tests || []).filter((t) => !t.ok).map((t) => t.name);
    const shaDiffers = Array.isArray(row.json) && row.json.length === 1 && row.json[0].sha256 !== want.sha;
    reasons.length = 0;
    if (row.error || row.loadError) reasons.push("error");
    if (!shaDiffers) reasons.push("in-page sha did not change");
    if (JSON.stringify(failed) !== JSON.stringify(["group vectors"])) reasons.push(`failed tests ${JSON.stringify(failed)}`);
    row.negative = true;
  }
  row.ok = reasons.length === 0;
  row.reasons = reasons;
  ok &&= row.ok;
  console.log("VECTORS " + JSON.stringify(row));
}
console.log(`VECTORS-ALL ${ok ? "PASS" : "FAIL"} (${runs.length} browser runs)`);
process.exit(ok ? 0 : 1);
