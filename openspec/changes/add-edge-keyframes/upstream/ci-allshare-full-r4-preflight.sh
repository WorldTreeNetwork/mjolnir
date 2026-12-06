#!/bin/bash
# Runs inside nix develop, before just ci. Exits nonzero before any CI check
# when the consumed tree is not the fresh pin recorded by the host.
set -eu
cd /nix/allshare-full-r4-src
IDENT=/opt/ci-allshare-full-r4-identity.txt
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
echo "PREFLIGHT_BUN $(bun --version)"
test -x "$(command -v git)"
if [[ -n "${ALLOW_HOST_TOOLCHAIN:-}" ]]; then
  echo "ALLOW_HOST_TOOLCHAIN is set" >&2
  exit 2
fi
echo "PREFLIGHT_GATE_OK"
exec just ci --all
