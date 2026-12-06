#!/bin/bash
# Runs inside nix develop. Formatter and type gates run before just ci.
# A nonzero gate exits here. just ci --all runs only after every gate is 0.
set -eu
cd /nix/allshare-full-r5-src
IDENT=/opt/ci-allshare-full-r5-identity.txt
test -f "$IDENT"
while read -r kind expect path; do
  case "$kind" in
    FILE)
      got=$(sha256sum "$path" | awk '{print $1}')
      echo "CONSUMED $path $got"
      test "$got" = "$expect"
      ;;
    FLAKE)
      got=$(sha256sum flake.nix | awk '{print $1}')
      echo "FLAKE_SHA $got"
      test "$got" = "$expect"
      ;;
    LOCK)
      got=$(sha256sum flake.lock | awk '{print $1}')
      echo "LOCK_SHA $got"
      test "$got" = "$expect"
      ;;
    INDEX)
      got=$(git write-tree)
      echo "INDEX_TREE $got"
      test "$got" = "$expect"
      ;;
  esac
done < "$IDENT"
pins=$(grep -c 'host: "127.0.0.1"' js/common/worklet.test.ts)
echo "HOST_PIN_COUNT $pins"
test "$pins" = 1
echo "HEAD $(git rev-parse HEAD)"
echo "COMMIT_TREE $(git rev-parse 'HEAD^{tree}')"
echo "NIXFMT $(nixfmt --version)"
nixfmt --version | grep -q '1.5.0'
nixfmt --check flake.nix nix/aggregate-modules-cer.nix nix/nixpkgs-inode-handles.nix
echo "NIXFMT_CHECK 0"
echo "PREFLIGHT_GIT $(command -v git) $(git --version)"
echo "PREFLIGHT_RUSTC $(rustc --version)"
echo "PREFLIGHT_RUSTFMT $(rustfmt --version)"
echo "PREFLIGHT_BUN $(bun --version)"
test -x "$(command -v git)"
# rustc 1.98.1 ships rustfmt 1.9.0-stable; both stamp commit 48a229cea.
rustc --version | grep -q '1.98.1'
rustfmt --version | grep -q '48a229cea'
if [[ -n "${ALLOW_HOST_TOOLCHAIN:-}" ]]; then
  echo "ALLOW_HOST_TOOLCHAIN is set" >&2
  exit 2
fi
cargo fmt --all --check
echo "CARGO_FMT_CHECK 0"
uv run --no-project python sh/js/install.py frozen
bun biome check --error-on-warnings \
  js/net/src/group.ts \
  js/net/src/internal.ts \
  js/net/src/track.ts \
  js/json/src/stream/stream.test.ts
echo "BIOME_CHECK 0"
python3 sh/js/workspace.py check --all
echo "CHECK_JS 0"
echo "PREFLIGHT_GATE_OK"
exec just ci --all
