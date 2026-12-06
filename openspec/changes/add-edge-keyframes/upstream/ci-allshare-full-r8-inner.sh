#!/bin/bash
# Strict just ci --all. CHECK_JOBS must already be 1. Does not read older source trees.
LOG=${FULL_LOG:?FULL_LOG is required}
case "$LOG" in
  /nix/ci-allshare-full-r8.log) ;;
  *) echo "refusing log path $LOG" >&2; exit 2 ;;
esac
exec >> "$LOG" 2>&1
set -eu
echo "FULL_START $(date -u +%Y-%m-%dT%H:%M:%SZ)"
test "${CHECK_JOBS:-}" = 1
echo "CHECK_JOBS_OUTER $CHECK_JOBS"
test "${CI_STRICT:-}" = 1
echo "CI_STRICT_OUTER $CI_STRICT"
for old in ci-allshare-full.log ci-allshare-full-r2.log ci-allshare-full-r3.log ci-allshare-full-r4.log ci-allshare-full-r5.log ci-allshare-full-r6.log ci-allshare-full-r7.log ci-allshare-full-r7-fmtcheck.log; do
  test ! -e "/nix/$old" || echo "PRESERVED $old"
done
test ! -e /nix/r6-preserved/moq-c8136d4a11a90367 || echo "PRESERVED_R6_BIN $(sha256sum /nix/r6-preserved/moq-c8136d4a11a90367)"
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y ca-certificates git
export PATH="/usr/bin:/bin:$PATH"
export SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
export NIX_SSL_CERT_FILE="$SSL_CERT_FILE"
export GIT_SSL_CAINFO="$SSL_CERT_FILE"
export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"
mkdir -p /etc/nix
printf "build-users-group =\nextra-experimental-features = nix-command flakes\nssl-cert-file = %s\n" "$SSL_CERT_FILE" > /etc/nix/nix.conf
export HOME=/nix/home USER=root
export CHECK_JOBS=1
export CI_STRICT=1
unset ALLOW_HOST_TOOLCHAIN || true
test -x "$HOME/.nix-profile/bin/nix"
# shellcheck disable=SC1091
. "$HOME/.nix-profile/etc/profile.d/nix.sh"
export PATH="/usr/bin:/bin:$HOME/.nix-profile/bin:$PATH"
rm -rf /nix/allshare-full-r8-src
mkdir -p /nix/allshare-full-r8-src
cp -a --no-preserve=ownership /moq/. /nix/allshare-full-r8-src/
if [[ -d /nix/allshare-full-r2-src/target ]]; then
  export CARGO_TARGET_DIR=/nix/allshare-full-r2-src/target
  echo "CARGO_TARGET_DIR $CARGO_TARGET_DIR"
else
  echo "CARGO_TARGET_DIR unset"
fi
test ! -e /nix/allshare-full-r6-src/flake.nix || echo "PRESERVED r6 source flake"
cd /nix/allshare-full-r8-src
echo "NIX $(nix --version)"
echo "SRC $(pwd)"
exec nix develop --accept-flake-config --command bash /opt/ci-allshare-full-r8-preflight.sh
