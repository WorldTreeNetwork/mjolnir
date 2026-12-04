#!/bin/bash
# One strict just ci --all. Host enforces the 7200s deadline.
# Does not set ALLOW_HOST_TOOLCHAIN and does not skip checks.
LOG=${FULL_LOG:?FULL_LOG is required}
case "$LOG" in
  /nix/ci-allshare-full-r2.log) ;;
  *) echo "refusing log path $LOG" >&2; exit 2 ;;
esac
test ! -e /nix/ci-allshare-full.log || echo "PRESERVED ci-allshare-full.log"
exec >> "$LOG" 2>&1
set -eu
echo "FULL_START $(date -u +%Y-%m-%dT%H:%M:%SZ)"
test ! -e /nix/ci-r4.log || echo "PRESERVED ci-r4.log"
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
# The profile symlink targets /nix/var, which exists only on this mount.
test -x "$HOME/.nix-profile/bin/nix"
# shellcheck disable=SC1091
. "$HOME/.nix-profile/etc/profile.d/nix.sh"
export PATH="/usr/bin:/bin:$HOME/.nix-profile/bin:$PATH"
# Leave the historical /nix/src tree and the interrupted r1 tree alone.
mkdir -p /nix/allshare-full-r2-src
cp -a --no-preserve=ownership /moq/. /nix/allshare-full-r2-src/
cd /nix/allshare-full-r2-src
echo "NIX $(nix --version)"
echo "HEAD $(git rev-parse HEAD)"
echo "COMMIT_TREE $(git rev-parse 'HEAD^{tree}')"
echo "INDEX_TREE $(git write-tree)"
test -s /opt/ci-full-preflight.sh
exec nix develop --accept-flake-config --command bash /opt/ci-full-preflight.sh
