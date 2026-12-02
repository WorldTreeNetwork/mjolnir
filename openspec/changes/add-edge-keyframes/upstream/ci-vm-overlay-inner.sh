#!/bin/bash
# One targeted github-runner-vm build with the modules.cer overlay.
# Declared deadline is enforced by the host, not by this script.
exec >> /nix/ci-vm-overlay.log 2>&1
set -eu
echo "DEADLINE_S 1500"
date -u +"START %Y-%m-%dT%H:%M:%SZ"
echo "INPUT disposable copy of 7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5 tree 7e3712eca9000316576381f2141dfbd217f8007e plus 0003 overlay"
echo "QUALIFICATION the retained nixpkgs base derivation was not executed"
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y ca-certificates git
export PATH="/usr/bin:/bin:$PATH"
export SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
export NIX_SSL_CERT_FILE="$SSL_CERT_FILE"
export GIT_SSL_CAINFO="$SSL_CERT_FILE"
mkdir -p /etc/nix
printf "build-users-group =\nextra-experimental-features = nix-command flakes\nssl-cert-file = %s\n" "$SSL_CERT_FILE" > /etc/nix/nix.conf
export HOME=/nix/home USER=root
# shellcheck disable=SC1091
. "$HOME/.nix-profile/etc/profile.d/nix.sh"
export PATH="/usr/bin:/bin:$HOME/.nix-profile/bin:$PATH"
rm -rf /nix/src
mkdir -p /nix/src
cp -a --no-preserve=ownership /moq/. /nix/src/
cd /nix/src
nix --version
set +e
nix build --accept-flake-config --no-link -L .#checks.x86_64-linux.github-runner-vm
status=$?
set -e
date -u +"END %Y-%m-%dT%H:%M:%SZ status=$status"
exit "$status"
