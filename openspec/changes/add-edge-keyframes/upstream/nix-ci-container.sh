#!/bin/bash
# Detached upstream CI in a disposable container. The Nix store is a task-owned
# directory on the host tmpfs path /tmp/moq-nix-store, so a dropped SSH session
# does not delete the download. Does not edit host DNS. Refuses to start a
# second container of the same name.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
NAME=moq-ci-8365537e
STORE=/tmp/moq-nix-store
TREE=/tmp/moq-ci-8365537e
NIXSRC=/tmp/nix-unpack/nix-2.31.2-x86_64-linux
SECCOMP=/tmp/moq-seccomp-docker29.9.2-iouring.json
LOGNAME=ci-r3.log
if docker ps -a --format '{{.Names}}' | grep -qx "$NAME"; then
  echo "already_present"
  docker ps -a --filter "name=^${NAME}$" --format '{{.Names}} {{.Status}}'
  exit 0
fi
test -f "$TREE/flake.nix"
test -x "$NIXSRC/install"
test -s "$SECCOMP"
test -c /dev/kvm
mkdir -p "$STORE"
docker run -d --name "$NAME" \
  --cpus=2 --memory=8g --memory-swap=8g --blkio-weight=100 \
  --dns 1.1.1.1 \
  --device /dev/kvm \
  --security-opt "seccomp=$SECCOMP" \
  -v "$STORE:/nix" \
  -v "$TREE:/moq:ro" \
  -v "$NIXSRC:/nixsrc:ro" \
  -v "$HERE/ci-full-preflight.sh:/opt/ci-full-preflight.sh:ro" \
  -e NIX_CONFIG="$(printf '%s\n' 'build-users-group =' 'extra-experimental-features = nix-command flakes' 'ssl-cert-file = /etc/ssl/certs/ca-certificates.crt')" \
  ubuntu:24.04 \
  bash -lc 'exec >> /nix/ci-r3.log 2>&1
set -eu
date -u +"START %Y-%m-%dT%H:%M:%SZ"
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y ca-certificates git
test -x /usr/bin/git
test -s /etc/ssl/certs/ca-certificates.crt
export PATH="/usr/bin:/bin:$PATH"
export SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
export GIT_SSL_CAINFO="$SSL_CERT_FILE"
export NIX_SSL_CERT_FILE="$SSL_CERT_FILE"
export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"
mkdir -p /etc/nix /nix/src /nix/home /nix/home/.cargo
printf "build-users-group =\nextra-experimental-features = nix-command flakes\nssl-cert-file = %s\n" "$SSL_CERT_FILE" > /etc/nix/nix.conf
printf "[net]\ngit-fetch-with-cli = true\n" > /nix/home/.cargo/config.toml
export HOME=/nix/home USER=root
if ! [ -e "$HOME/.nix-profile/etc/profile.d/nix.sh" ]; then
  (cd /nixsrc && ./install --no-daemon --yes --no-channel-add)
fi
. "$HOME/.nix-profile/etc/profile.d/nix.sh"
export PATH="/usr/bin:/bin:$HOME/.nix-profile/bin:$PATH"
rm -rf /nix/src
mkdir -p /nix/src
cp -a --no-preserve=ownership /moq/. /nix/src/
cd /nix/src
nix --version
test -s /opt/ci-full-preflight.sh
exec nix develop --accept-flake-config --command bash /opt/ci-full-preflight.sh
'
echo "started $NAME store=$STORE log=$STORE/$LOGNAME seccomp=$SECCOMP"
