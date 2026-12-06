#!/bin/bash
# Inside nix develop. Identity, format, and type gates run before just ci.
# A nonzero gate exits here. just ci --all runs only after every gate is 0.
# The justfile test recipe sets KIO_DENY_HOST_TIMERS, CARGO_BUILD_WARNINGS,
# and RUSTC_WORKSPACE_WRAPPER. This script does not invoke nextest itself.
set -eu
cd /nix/allshare-full-r8-src
IDENT=/opt/ci-allshare-full-r8-identity.txt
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
echo "NIXFMT $(nixfmt --version)"
nixfmt --version | grep -q '1.5.0'
nixfmt --check flake.nix nix/aggregate-modules-cer.nix nix/nixpkgs-inode-handles.nix
echo "NIXFMT_CHECK 0"
echo "PREFLIGHT_GIT $(command -v git) $(git --version)"
echo "PREFLIGHT_RUSTC $(rustc --version)"
echo "PREFLIGHT_RUSTFMT $(rustfmt --version)"
echo "PREFLIGHT_BUN $(bun --version)"
test -x "$(command -v git)"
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
  js/json/src/stream/stream.test.ts \
  js/clock/src/guard.test.ts
echo "BIOME_CHECK 0"
python3 sh/js/workspace.py check --all
echo "CHECK_JS 0"
# Exact dispatch bodies for check rs and check rs_cross when the list is --all.
# lint-changed and cross-lint-changed set CARGO_BUILD_WARNINGS=deny and the
# clippy-driver workspace wrapper. This is not cargo fmt and not a direct cargo check.
echo "CLIPPY_GATE check rs"
just rs lint-changed --all
echo "CHECK_RS 0"
echo "CLIPPY_GATE check rs_cross"
just rs cross-lint-changed --all
echo "CHECK_RS_CROSS 0"
echo "PREFLIGHT_GATE_OK"
echo "JUST_CI_ARGV just ci --all"
exec env CHECK_JOBS=1 CI_STRICT=1 just ci --all
