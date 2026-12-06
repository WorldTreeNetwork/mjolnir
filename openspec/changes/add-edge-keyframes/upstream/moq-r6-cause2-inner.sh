#!/bin/bash
exec >> /nix/ci-r6-cause2.log 2>&1
set -eu
echo "CAUSE2_START $(date -u +%Y-%m-%dT%H:%M:%SZ)"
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
BIN=/nix/r6-preserved/moq-c8136d4a11a90367
echo "BIN $(sha256sum "$BIN")"
cat > /tmp/clock-jump.ts << 'TS'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
const src = "/nix/allshare-full-r6-src/js/clock/src";
// The second performance.now() call is arm()'s first check. A +20ms step makes a 5ms
// deadline already due (timer stays unset) and leaves a 50ms deadline in the future.
const fixture = `
import { test } from "bun:test";
import { Duration, sleep } from "${src}/index.ts";
const real = performance.now.bind(performance);
let n = 0;
let skewAfter = 1e15;
performance.now = () => {
  const i = n++;
  return real() + (i >= skewAfter ? 20 : 0);
};
const ms = (n) => Duration.millis(n);
// sleep() reads the clock, then arm() reads it again before returning.
// The second read is 20ms later, so 5ms is already due and 50ms still arms.
test("races sleep to prove nothing happened", async () => {
  skewAfter = n + 1;
  await Promise.race([new Promise(() => {}), sleep(ms(5))]);
});
test("waits 50ms on the real clock", async () => {
  skewAfter = n + 1;
  await sleep(ms(50));
});
`;
const dir = mkdtempSync(join(tmpdir(), "moq-clock-jump-"));
writeFileSync(join(dir, "bunfig.toml"), `[test]\npreload = [${JSON.stringify(join(src, "preload.ts"))}]\n`);
writeFileSync(join(dir, "fixture.test.ts"), fixture);
const run = Bun.spawnSync(["bun", "test", "--reporter=junit", "--reporter-outfile=report.xml"], { cwd: dir });
const report = readFileSync(join(dir, "report.xml"), "utf8");
console.log("JUMP_STATUS", run.exitCode);
for (const m of report.matchAll(/<testcase name="([^"]+)"[^>]*?(\/?)>/g)) {
  console.log("JUMP_TAG", (m[2] ? "pass" : "fail"), m[1]);
}
console.log("JUMP_STDERR_TIMER", run.stderr.toString().includes("a timer fired on the host clock"));
rmSync(dir, { recursive: true, force: true });
TS
bun /tmp/clock-jump.ts
echo "CAUSE2_DONE"
IN
echo "CAUSE2_END $(date -u +%Y-%m-%dT%H:%M:%SZ)"
