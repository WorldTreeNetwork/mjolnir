#!/bin/bash
# Runs inside nix develop, before just ci. Exits nonzero before any CI check
# when the consumed tree is not the fresh formatted pin.
set -eu
cd /nix/allshare-full-r3-src
FLAKE_EXPECT=780886d87d9a307e4d12624c2bccd0b5161bb456e4df99f18cba55adf18b154f
LOCK_EXPECT=e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9
flake=$(sha256sum flake.nix | awk '{print $1}')
lock=$(sha256sum flake.lock | awk '{print $1}')
echo "FLAKE_SHA $flake"
echo "LOCK_SHA $lock"
test "$flake" = "$FLAKE_EXPECT"
test "$lock" = "$LOCK_EXPECT"
pins=$(grep -c 'host: "127.0.0.1"' js/common/worklet.test.ts)
echo "HOST_PIN_COUNT $pins"
test "$pins" = 1
echo "HEAD $(git rev-parse HEAD)"
echo "COMMIT_TREE $(git rev-parse 'HEAD^{tree}')"
echo "INDEX_TREE $(git write-tree)"
echo "NIXFMT $(nixfmt --version)"
nixfmt --check flake.nix nix/aggregate-modules-cer.nix nix/nixpkgs-inode-handles.nix
echo "NIXFMT_CHECK 0"
echo "PREFLIGHT_GIT $(command -v git) $(git --version)"
echo "PREFLIGHT_RUSTC $(rustc --version)"
echo "PREFLIGHT_BUN $(bun --version)"
test -x "$(command -v git)"
if [[ -n "${ALLOW_HOST_TOOLCHAIN:-}" ]]; then
  echo "ALLOW_HOST_TOOLCHAIN is set" >&2
  exit 2
fi
echo "PREFLIGHT_GATE_OK"
exec just ci --all
