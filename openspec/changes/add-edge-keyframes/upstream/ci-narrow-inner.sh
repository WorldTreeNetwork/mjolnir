#!/bin/bash
# Inside the disposable container. Copies each tree. Does not symlink one
# tree at the other. Installs each tree's own frozen bun lock before the
# worklet test. Prints STATUS lines even when a command fails.
set -eu
# shellcheck disable=SC1091
. /opt/ci-status.sh
export STATUS_LOG=/nix/ci-narrow-status.txt
: >"$STATUS_LOG"
run_status() {
    local name="$1"
    shift
    local status=0
    set +e
    "$@"
    status=$?
    set -e
    printf '%s_STATUS=%s\n' "$name" "$status" | tee -a "$STATUS_LOG"
    return 0
}

export DEBIAN_FRONTEND=noninteractive
apt-get update
run_status APT_GIT apt-get install -y ca-certificates git
test -x /usr/bin/git
export GIT=/usr/bin/git
export SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
export GIT_SSL_CAINFO="$SSL_CERT_FILE"
export NIX_SSL_CERT_FILE="$SSL_CERT_FILE"
export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"
export HOME=/nix/home USER=root
export PATH="/usr/bin:/bin:${PATH}"
mkdir -p /etc/nix "$HOME/.cargo" /nix/work
printf 'build-users-group =\nextra-experimental-features = nix-command flakes\nssl-cert-file = %s\n' "$SSL_CERT_FILE" >/etc/nix/nix.conf
printf '[net]\ngit-fetch-with-cli = true\n' >"$HOME/.cargo/config.toml"
if ! [[ -e "$HOME/.nix-profile/etc/profile.d/nix.sh" ]]; then
    (cd /nixsrc && ./install --no-daemon --yes --no-channel-add)
fi
# shellcheck disable=SC1091
. "$HOME/.nix-profile/etc/profile.d/nix.sh"
export PATH="/usr/bin:/bin:$HOME/.nix-profile/bin:$PATH"

date -u +"START %Y-%m-%dT%H:%M:%SZ"
echo "GIT=$("$GIT" --version)"
# Fresh copies. A previous /nix/src from the full CI is not reused: it is the
# port tree and its node_modules must not satisfy the base test.
rm -rf /nix/work/port /nix/work/base
cp -a --no-preserve=ownership /port/. /nix/work/port/
cp -a --no-preserve=ownership /base/. /nix/work/base/
# Refuse a copy that still points at the other tree.
escaped=$(find /nix/work/port /nix/work/base -type l -print0 | xargs -0 -r readlink | grep -E '^/(port|base)/' || true)
if [[ -n "$escaped" ]]; then
    echo "symlink escaped the copy" >&2
    printf '%s\n' "$escaped" >&2
    exit 1
fi

install_tree() {
    local name="$1" root="$2"
    echo "TREE_$name $("$GIT" -C "$root" rev-parse HEAD) $("$GIT" -C "$root" rev-parse 'HEAD^{tree}')"
    sha256sum "$root/bun.lock" | awk -v n="$name" '{print "LOCK_" n "=" $1}'
    # bun is provided by the devshell. nix develop --command is not a login shell.
}

cd /nix/work/port
# One devshell for both installs and the one-file test. bash -c keeps PATH.
nix --version
exec nix develop --accept-flake-config --command bash /opt/ci-narrow-nix.sh
