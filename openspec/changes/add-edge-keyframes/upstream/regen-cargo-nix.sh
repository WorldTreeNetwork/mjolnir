#!/bin/bash
# Regenerate nix/Cargo.nix in the local upstream scratch. The only manifest
# change vs d49d055e is moq-net features = ["async"] in rs/moq-webrtc/Cargo.toml.
# Cargo.lock is unchanged. This does not change runtime code and does not push.
# Set RUN_REGEN=1. Set COMMIT_REGEN=1 to commit inside the scratch only.
set -eu
if [[ "${RUN_REGEN:-}" != 1 ]]; then
    echo "refusing: set RUN_REGEN=1 after the Framework slot is free" >&2
    exit 2
fi
ROOT=${ROOT:-/tmp/moq-ci-8365537e}
GIT=${GIT:-/usr/bin/git}
if [[ ! -x "$GIT" ]]; then
    GIT=$(command -v git)
fi
cd "$ROOT"
test "$("$GIT" rev-parse 'HEAD^{tree}')" = "2033974d06b1e6f91beb650c1b6fe8284ea31e93" || {
    echo "scratch tree is not 2033974d; refusing" >&2
    exit 2
}
export PATH="/usr/bin:/bin:${PATH}"
# Not a login shell. just rs cargo-nix is sh/rs/cargo-nix.sh with no --check.
nix develop --accept-flake-config --command bash -c 'set -eu; command -v git; command -v nixfmt; just rs cargo-nix'
"$GIT" diff --stat -- nix/Cargo.nix nix/crate-hashes.json
if [[ "${COMMIT_REGEN:-}" != 1 ]]; then
    echo "generated; not committed. Set COMMIT_REGEN=1 to commit in this scratch only."
    exit 0
fi
"$GIT" add nix/Cargo.nix nix/crate-hashes.json
"$GIT" commit -m "Regenerate nix/Cargo.nix for the moq-net async feature."
echo "scratch $($GIT rev-parse HEAD) tree $($GIT rev-parse 'HEAD^{tree}')"
echo "format-patch next: git format-patch -1 --stdout > the export patch, then hash it. Do not push."
