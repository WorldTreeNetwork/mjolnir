#!/bin/bash
# Inside nix develop. Identity must match the fresh staged tree.
# Format and type gates are not repeated here: the consumed bytes match the
# r5 tree whose cargo fmt, biome, and check js already passed. just ci still
# runs every check. CHECK_JOBS must be 1 or this exits before just.
set -eu
cd /nix/allshare-full-r6-src
IDENT=/opt/ci-allshare-full-r6-identity.txt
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
echo "EFFECTIVE_CHECK_JOBS ${CHECK_JOBS:-unset}"
test "${CHECK_JOBS:-}" = 1
dispatch_line=$(grep -n '^limit=${CHECK_JOBS:-3}$' sh/dispatch.sh)
echo "DISPATCH_LIMIT_SOURCE $dispatch_line"
echo "CI_STRICT_OUTER ${CI_STRICT:-unset}"
test "${CI_STRICT:-}" = 1
echo "NEXTEST_PROFILE_OUTER ${NEXTEST_PROFILE:-unset-until-just}"
if [[ -n "${ALLOW_HOST_TOOLCHAIN:-}" ]]; then
  echo "ALLOW_HOST_TOOLCHAIN is set" >&2
  exit 2
fi
echo "PREFLIGHT_REUSE r5-log 174d869befe1d06301cdcb00e0dba9a1d8a0963d850581e201192c71259e5510"
echo "PREFLIGHT_REUSE_GATES nixfmt=0 cargo_fmt=0 biome=0 check_js=0"
echo "PREFLIGHT_RUSTC $(rustc --version)"
echo "PREFLIGHT_BUN $(bun --version)"
echo "PREFLIGHT_GATE_OK"
exec env CHECK_JOBS=1 CI_STRICT=1 just ci --all
