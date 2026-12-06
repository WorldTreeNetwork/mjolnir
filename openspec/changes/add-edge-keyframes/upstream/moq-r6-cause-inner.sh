#!/bin/bash
exec >> /nix/ci-r6-cause.log 2>&1
set -eu
echo "CAUSE_START $(date -u +%Y-%m-%dT%H:%M:%SZ)"
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq ca-certificates git >/dev/null
export PATH="/usr/bin:/bin:$PATH"
export SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
export NIX_SSL_CERT_FILE="$SSL_CERT_FILE"
mkdir -p /etc/nix
printf "build-users-group =\nextra-experimental-features = nix-command flakes\nssl-cert-file = %s\n" "$SSL_CERT_FILE" > /etc/nix/nix.conf
export HOME=/nix/home USER=root
. "$HOME/.nix-profile/etc/profile.d/nix.sh"
export PATH="/usr/bin:/bin:$HOME/.nix-profile/bin:$PATH"
cd /nix/allshare-full-r6-src
nix develop --accept-flake-config --command bash -s << 'IN'
set -eu
cd /nix/allshare-full-r6-src
echo "BUN $(bun --version)"
echo "NEXTEST $(cargo nextest --version)"
BIN=/nix/r6-preserved/moq-c8136d4a11a90367
echo "BIN $(sha256sum "$BIN")"
unset MOQ_CONNECT MOQ_HOP || true
echo "ENV_MOQ $(env | grep '^MOQ_' || true)"
FILTER=publish::tests::ts_passthrough_crosses_a_relay_through_a_flagged_jump
echo "RUST_EXACT_BEGIN $(date -u +%H:%M:%S)"
set +e
KIO_DENY_HOST_TIMERS=1 timeout 180 "$BIN" "$FILTER" --test-threads=1 --nocapture
echo "RUST_EXACT_EXIT $?"
set -e
echo "CLOCK_BEGIN"
cd js/clock
set +e
timeout 60 bun test src/guard.test.ts
echo "CLOCK_EXIT $?"
set -e
# One controlled probe: same fixture, keep the junit, print each testcase tag.
mkdir -p /tmp/clock-probe
# Reuse the package's own test by running bun with the reporter and not deleting.
# The production test deletes its temp dir. This copy prints the tags and the stderr lines.
cat > /tmp/clock-probe/run.ts << 'TS'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const src = "/nix/allshare-full-r6-src/js/clock/src";
const fixture = `
import { test } from "bun:test";
import { Duration, sleep, timeout, yieldNow } from "${src}/index.ts";
import { hostTime } from "${src}/test.ts";
const ms = (n) => Duration.millis(n);
test("waits 50ms on the real clock", async () => { await sleep(ms(50)); });
test("races sleep to prove nothing happened", async () => { await Promise.race([new Promise(() => {}), sleep(ms(5))]); });
test("a watchdog on progress that settles first", async () => { await timeout(ms(1000), Promise.resolve(1)); });
test("a sleep already due", async () => { await sleep(Duration.ZERO); });
test("opted out with hostTime", async () => { hostTime(); await sleep(ms(5)); });
test("leaks a timer past its end", () => { void sleep(ms(5)); });
test("runs while an earlier test's timer fires", async () => {
  const end = performance.now() + 20;
  while (performance.now() < end) await yieldNow();
});
`;
const dir = mkdtempSync(join(tmpdir(), "moq-clock-guard-"));
writeFileSync(join(dir, "bunfig.toml"), `[test]\npreload = [${JSON.stringify(join(src, "preload.ts"))}]\n`);
writeFileSync(join(dir, "fixture.test.ts"), fixture);
const run = Bun.spawnSync(["bun", "test", "--reporter=junit", "--reporter-outfile=report.xml"], { cwd: dir });
const report = readFileSync(join(dir, "report.xml"), "utf8");
console.log("PROBE_STATUS", run.exitCode);
console.log("PROBE_TAGS");
for (const m of report.matchAll(/<testcase name="([^"]+)"[^>]*?(\/?)>/g)) {
  console.log((m[2] ? "pass" : "fail") + " " + m[1]);
}
const err = run.stderr.toString();
console.log("PROBE_STDERR_HAS_TIMER", err.includes("a timer fired on the host clock"));
const lines = err.split("\n").filter((l) => l.includes("timer fired") || l.includes("(fail)") || l.includes("(pass)"));
console.log(lines.join("\n"));
rmSync(dir, { recursive: true, force: true });
TS
bun /tmp/clock-probe/run.ts
# One scheduling probe: the race case alone, then behind the leak, and a sync-continuation log.
cat > /tmp/clock-probe/order.ts << 'TS'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const src = "/nix/allshare-full-r6-src/js/clock/src";
function child(name: string, body: string) {
  const dir = mkdtempSync(join(tmpdir(), "moq-clock-order-"));
  writeFileSync(join(dir, "bunfig.toml"), `[test]\npreload = [${JSON.stringify(join(src, "preload.ts"))}]\n`);
  writeFileSync(join(dir, "fixture.test.ts"), body);
  const run = Bun.spawnSync(["bun", "test", "--reporter=junit", "--reporter-outfile=report.xml"], { cwd: dir });
  const report = readFileSync(join(dir, "report.xml"), "utf8");
  console.log("ORDER", name, "status", run.exitCode);
  for (const m of report.matchAll(/<testcase name="([^"]+)"[^>]*?(\/?)>/g)) {
    console.log("ORDER_TAG", name, (m[2] ? "pass" : "fail"), m[1]);
  }
  const err = run.stderr.toString();
  const out = run.stdout.toString();
  console.log("ORDER_STDERR_TIMER", name, err.includes("a timer fired on the host clock"));
  for (const line of (out + "\n" + err).split("\n")) {
    if (line.includes("ORDER_SYNC")) console.log("ORDER_CHILD", name, line.trim());
  }
  rmSync(dir, { recursive: true, force: true });
}
const header = `import { test } from "bun:test";
import { Duration, sleep } from "${src}/index.ts";
import { guard } from "${src}/host.ts";
const ms = (n) => Duration.millis(n);
`;
const raceBody = `test("races sleep to prove nothing happened", async () => {
  const owner = guard.test;
  let thenEq = "no-then";
  await Promise.race([
    new Promise(() => {}),
    sleep(ms(5)).then(() => { thenEq = String(owner === guard.test); }),
  ]);
  console.log("ORDER_SYNC thenEq=" + thenEq + " afterEq=" + (owner === guard.test));
});
`;
child("race-alone", header + raceBody);
child("race-after-leak", header + `test("leaks a timer past its end", () => { void sleep(ms(5)); });\n` + raceBody);
console.log("ORDER_DONE");
TS
bun /tmp/clock-probe/order.ts
echo "CAUSE_INNER_DONE"
IN
echo "CAUSE_END $(date -u +%Y-%m-%dT%H:%M:%SZ)"
