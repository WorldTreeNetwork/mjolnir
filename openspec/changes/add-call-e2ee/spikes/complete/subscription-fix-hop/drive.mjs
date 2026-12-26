// Driver for the relay-hop check (mjolnir-rurh.9.2). One cold join per relay process.
//   node drive.mjs <browser: brave|firefox> <variant: before|after> <plan: steady|quiet> <hold: 0|1> <count> <label>
// Loopback only. Each join: new relay (new key, new certificate), new browser, publisher page,
// then a reader page. Tokens and keys live in the run directory, which is deleted after the join.
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { X509Certificate } from "node:crypto";
import { readFileSync, writeFileSync, existsSync, mkdirSync, rmSync, appendFileSync, statSync } from "node:fs";
import { join, dirname, extname } from "node:path";
import { fileURLToPath } from "node:url";

const H = dirname(dirname(fileURLToPath(import.meta.url)));
const PW = process.env.PW;
const { chromium, firefox } = await import(`${PW}/index.mjs`);
const [browserName, variant, plan, hold, countArg, label] = process.argv.slice(2);
const BIN = join(H, "target/debug/harness");
const OUT = join(H, "results");
mkdirSync(OUT, { recursive: true });
const WINDOW = Number(process.env.WINDOW ?? 6000);
const sleep = (n) => new Promise((r) => setTimeout(r, n));

const server = createServer((req, res) => {
  const p = new URL(req.url, "http://x").pathname;
  const m = /^\/(before|after)\/(index\.html|hop\.js)$/.exec(p);
  if (!m) return void res.writeHead(404).end();
  res.writeHead(200, { "content-type": extname(p) === ".js" ? "text/javascript" : "text/html", "cache-control": "no-store" });
  res.end(readFileSync(join(H, m[1], "www", m[2])));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const base = `http://127.0.0.1:${server.address().port}`;

async function launch() {
  if (browserName === "brave")
    return chromium.launch({ executablePath: "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser", headless: true });
  return firefox.launch({ channel: "moz-firefox", headless: true });
}

/** Relay log lines, by hop. Downstream = the reader's requests reaching the relay; upstream = what the relay opened to the publisher. */
function relayCounts(log) {
  const text = readFileSync(log, "utf8");
  const count = (re) => (text.match(re) ?? []).length;
  return {
    bytes: statSync(log).size,
    // Reader to relay: FETCH streams the relay received, and how they ended.
    received: count(/lite::publisher: fetch started/g),
    receivedError: count(/lite::publisher: fetch error/g),
    receivedCancelled: count(/lite::publisher: fetch cancelled/g),
    receivedComplete: count(/lite::publisher: fetch complete/g),
    // Relay to publisher: FETCH streams the relay opened, and how they ended.
    opened: count(/lite::subscriber: fetch started/g),
    openedRefused: count(/lite::subscriber: fetch refused/g),
    openedNotServed: count(/lite::subscriber: fetch not served/g),
    openedAbandoned: count(/lite::subscriber: fetch abandoned/g),
    subscribesReceived: count(/lite::publisher: subscribed started/g),
    subscribesOpened: count(/lite::subscriber: subscribe started/g),
  };
}

async function one(i) {
  const P = join(H, "run", `${label}-${i}`);
  mkdirSync(P, { recursive: true });
  const relay = spawn(BIN, ["relay", P], { env: { ...process.env, RUST_LOG: "warn,moq_relay=info,moq_net=debug", NO_COLOR: "1" }, stdio: ["ignore", "pipe", "pipe"] });
  const logPath = join(P, "relay.log");
  writeFileSync(logPath, "");
  relay.stdout.on("data", (d) => appendFileSync(logPath, d));
  relay.stderr.on("data", (d) => appendFileSync(logPath, d));
  const row = { label, i, browser: browserName, variant, plan, hold: hold === "1" };
  let browser;
  try {
    for (let n = 0; !existsSync(join(P, "relay.txt")); n++) {
      if (n > 200) throw new Error("relay did not start");
      await sleep(50);
    }
    const addr = readFileSync(join(P, "relay.txt"), "utf8").trim();
    const hash = new X509Certificate(readFileSync(join(P, "relay.pem"))).fingerprint256.replaceAll(":", "").toLowerCase();
    const mint = (who) => execFileSync(BIN, ["mint", P, "room", who, "600"], { encoding: "utf8" }).trim();
    const url = (v, role, jwt, extra) => `${base}/${v}/index.html?role=${role}&relay=${encodeURIComponent(`https://${addr}/`)}&hash=${hash}&jwt=${jwt}${extra}`;
    browser = await launch();
    row.browserVersion = browser.version();
    const pub = await (await browser.newContext()).newPage();
    // The publisher is always the working-tree build: the change does not touch the publishing side.
    await pub.goto(url("after", "pub", mint("alice"), `&plan=${plan}`));
    await pub.waitForFunction("window.ready || window.fatal", null, { timeout: 20000 });
    if (await pub.evaluate("window.fatal")) throw new Error(`publisher: ${await pub.evaluate("window.fatal")}`);
    await pub.waitForFunction("window.info().written.length >= 2", null, { timeout: 20000 });
    const info = await pub.evaluate("window.info()");
    const sub = await (await browser.newContext()).newPage();
    await sub.goto(url(variant, "sub", mint("bob"), `&epoch=${info.epoch}&hold=${hold}`));
    await sub.waitForFunction("window.ready || window.fatal", null, { timeout: 30000 });
    if (await sub.evaluate("window.fatal")) throw new Error(`reader: ${await sub.evaluate("window.fatal")}`);
    let resumeAt;
    if (plan !== "steady") {
      await pub.waitForFunction(`window.info().written.length >= ${plan === "quiet" ? 3 : 6}`, null, { timeout: 90000 });
      resumeAt = (await sub.evaluate("window.clock()")) - 150;
    }
    await sleep(WINDOW);
    const r0 = JSON.parse(await sub.evaluate("window.result()"));
    // The reader leaves, then the counts are read: nothing is in flight when they are compared.
    await Promise.race([sub.evaluate("window.close()").catch((e) => (row.closeError = String(e))), sleep(3000)]);
    await sleep(700);
    const r = { ...JSON.parse(await sub.evaluate("window.result()")), marks: r0.marks, errors: r0.errors, delivered: r0.delivered };
    if (resumeAt !== undefined) row.afterResume = JSON.parse(await sub.evaluate(`window.after(${resumeAt})`));
    const end = await pub.evaluate("window.info()");
    Object.assign(row, {
      written: end.written, publisherReceived: end.received,
      readerSent: r.fetchSent, perTrack: r.perTrack, holdReceipt: r.hold,
      gated: r.gated, subscribes: r.subscribes, firstGroup: r.firstGroup, starts: r.starts,
      marks: r.marks, delivered: r.delivered, events: r.events, refused: r.refused, errors: r.errors,
      connected: r.connected, announced: r.announced, observedUntil: r.now,
    });
  } catch (e) {
    row.error = String(e?.stack ?? e);
  } finally {
    await browser?.close().catch(() => {});
    writeFileSync(join(P, "stop"), "");
    await Promise.race([new Promise((r) => relay.on("exit", r)), sleep(3000)]);
    relay.kill("SIGKILL");
    await sleep(100);
    try {
      row.relay = relayCounts(logPath);
    } catch (e) {
      row.relayError = String(e);
    }
    if (process.env.KEEP_LOG) writeFileSync(join(OUT, `${label}-${i}.relay.log`), readFileSync(logPath, "utf8").replace(/eyJ[A-Za-z0-9_.-]+/g, "[TOKEN]"));
    rmSync(P, { recursive: true, force: true });
  }
  appendFileSync(join(OUT, `${label}.jsonl`), JSON.stringify(row) + "\n");
  const t = row.perTrack ?? {};
  console.log(
    `${label} #${i} ${row.error ? "ERROR " + row.error.split("\n")[0] : `sent=${row.readerSent} cat=${t["catalog.json"]?.fetches} video=${t.video?.fetches} audio=${t.audio?.fetches} manifest=${t["bridge.tracks"]?.fetches} pubRecv=${JSON.stringify(row.publisherReceived)} relayRecv=${row.relay?.received} relayOpened=${row.relay?.opened} raced=${JSON.stringify((row.gated ?? []).map((g) => `${g.track}:${g.groupFirst}`))} hold=${row.holdReceipt} delivered=${JSON.stringify(Object.fromEntries(Object.entries(row.delivered ?? {}).map(([k, v]) => [k, v.slice(0, 3)])))}${row.afterResume ? " afterResume=" + JSON.stringify(row.afterResume) : ""} errors=${JSON.stringify(row.errors)}`}`,
  );
}
const from = Number(process.env.IDX ?? 1);
for (let i = from; i < from + Number(countArg); i++) await one(i);
server.close();
