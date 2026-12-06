// Probe: does this Playwright Firefox expose WebTransport in a secure (127.0.0.1) context?
// Usage: node ffprobe.mjs <playwright dir> <url>
const [pwDir, url] = process.argv.slice(2);
const { firefox } = await import(`${pwDir}/node_modules/playwright/index.mjs`);
for (const prefs of [{}, { "network.webtransport.enabled": true, "network.webtransport.datagrams.enabled": true }]) {
  const b = await firefox.launch({ firefoxUserPrefs: prefs });
  const p = await (await b.newContext()).newPage();
  await p.goto(url);
  const r = await p.evaluate(() => ({ secure: window.isSecureContext, wt: typeof WebTransport, ua: navigator.userAgent, origin: location.origin }));
  console.log(JSON.stringify({ exe: firefox.executablePath(), version: b.version(), prefs: Object.keys(prefs).length ? "webtransport prefs on" : "defaults", ...r }));
  await b.close();
}
