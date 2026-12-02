#!/bin/bash
# One targeted github-runner-vm build after the nix-store handles patch.
# Host enforces the 1500s deadline. No privilege change.
exec >> /nix/ci-handles-vm.log 2>&1
set -eu
echo "DEADLINE_S 1500"
date -u +"START %Y-%m-%dT%H:%M:%SZ"
echo "INPUT disposable 7bdae500 plus 0003 and 0005"
echo "QUALIFICATION retained unpatched nixpkgs base linux-modules derivation was not executed"
echo "PRESERVED previous VM failure log ci-vm-overlay.log"
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y ca-certificates git patch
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
git add nix/aggregate-modules-cer.nix nix/nixpkgs-inode-handles.nix nix/virtiofsd-nix-store-handles.patch
nix --version
git rev-parse HEAD
git status --short
set +e
nix build --accept-flake-config --no-link -L .#checks.x86_64-linux.github-runner-vm
status=$?
set -e
date -u +"END %Y-%m-%dT%H:%M:%SZ status=$status"
exit "$status"
