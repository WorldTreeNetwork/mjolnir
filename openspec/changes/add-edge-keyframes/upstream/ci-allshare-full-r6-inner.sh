#!/bin/bash
# Strict just ci --all. CHECK_JOBS must already be 1. Does not read older source trees.
LOG=${FULL_LOG:?FULL_LOG is required}
case "$LOG" in
  /nix/ci-allshare-full-r6.log) ;;
  *) echo "refusing log path $LOG" >&2; exit 2 ;;
esac
exec >> "$LOG" 2>&1
set -eu
echo "FULL_START $(date -u +%Y-%m-%dT%H:%M:%SZ)"
test "${CHECK_JOBS:-}" = 1
echo "CHECK_JOBS_OUTER $CHECK_JOBS"
test ! -e /nix/ci-allshare-full.log || echo "PRESERVED ci-allshare-full.log"
test ! -e /nix/ci-allshare-full-r2.log || echo "PRESERVED ci-allshare-full-r2.log"
test ! -e /nix/ci-allshare-full-r3.log || echo "PRESERVED ci-allshare-full-r3.log"
test ! -e /nix/ci-allshare-full-r4.log || echo "PRESERVED ci-allshare-full-r4.log"
test ! -e /nix/ci-allshare-full-r5.log || echo "PRESERVED ci-allshare-full-r5.log"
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
rm -rf /nix/allshare-full-r6-src
mkdir -p /nix/allshare-full-r6-src
cp -a --no-preserve=ownership /moq/. /nix/allshare-full-r6-src/
if [[ -d /nix/allshare-full-r2-src/target ]]; then
  export CARGO_TARGET_DIR=/nix/allshare-full-r2-src/target
  echo "CARGO_TARGET_DIR $CARGO_TARGET_DIR"
else
  echo "CARGO_TARGET_DIR unset"
fi
test ! -e /nix/allshare-full-r2-src/flake.nix || echo "PRESERVED r2 source flake"
test ! -e /nix/allshare-full-r5-src/flake.nix || echo "PRESERVED r5 source flake"
cd /nix/allshare-full-r6-src
echo "NIX $(nix --version)"
echo "SRC $(pwd)"
exec nix develop --accept-flake-config --command bash /opt/ci-allshare-full-r6-preflight.sh
