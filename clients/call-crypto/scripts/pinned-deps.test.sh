#!/usr/bin/env bash
# Mutant checks for scripts/pinned-deps.sh. Uses private temporary copies only: the shared moq
# checkout and Bun cache are never modified. Prints one line per case; exits non-zero on any miss.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
S="$HERE/pinned-deps.sh"
MOQ=${MOQ:-$HOME/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522}
CACHE=${BUN_CACHE:-$HOME/.bun/install/cache}
T=$(mktemp -d "${TMPDIR:-/tmp}/pinned-deps-test.XXXXXX"); trap 'rm -rf "$T"' EXIT
fail=0
ok() { echo "PASS $1"; }
bad() { echo "FAIL $1"; fail=1; }
fresh_cache() { rm -rf "$T/cache"; mkdir -p "$T/cache/@types"; for p in uuid@14.0.3 pako@3.0.3 zod@4.6.7; do cp -Rp "$CACHE/$p@@@1" "$T/cache/"; done; cp -Rp "$CACHE/@types/node@26.6.11@@@1" "$T/cache/@types/"; }
expect_refused() { # name, env...
  local name=$1; shift
  local before; before=$("$S" verify 2>&1 | tail -1)
  if env "$@" "$S" >"$T/out" 2>&1; then bad "$name: accepted"; else
    if "$S" verify >/dev/null 2>&1; then ok "$name: refused, node_modules unchanged ($(grep -m1 -E 'differ|refused|lacks|missing' "$T/out"))"; else bad "$name: refused but node_modules damaged"; fi
  fi
}

"$S" >/dev/null && "$S" verify >/dev/null && ok "baseline install + verify" || bad "baseline"

fresh_cache; echo "// tamper" >> "$T/cache/uuid@14.0.3@@@1/dist/index.js"
expect_refused "cache byte tamper (uuid dist)" BUN_CACHE="$T/cache"

fresh_cache; echo extra > "$T/cache/zod@4.6.7@@@1/extra.js"
expect_refused "cache extra file (zod)" BUN_CACHE="$T/cache"

fresh_cache; rm "$T/cache/pako@3.0.3@@@1/LICENSE"
expect_refused "cache missing license text (pako)" BUN_CACHE="$T/cache"

fresh_cache; ln -s /etc/hosts "$T/cache/pako@3.0.3@@@1/dist/hosts.js"
expect_refused "cache symlink (pako)" BUN_CACHE="$T/cache"

fresh_cache; chmod 755 "$T/cache/@types/node@26.6.11@@@1/package.json"
if BUN_CACHE="$T/cache" "$S" >/dev/null 2>&1; then ok "cache mode bit normalized to 644 (accepted, tree identical)"; else bad "mode normalization"; fi

git init -q "$T/empty"
expect_refused "moq repo lacking the pin" MOQ="$T/empty"

git clone -q --shared --no-checkout "$MOQ" "$T/moq" && git -C "$T/moq" checkout -q 4a6f522483168ace392718d68b58a402533c897d
echo "export const evil = 1;" > "$T/moq/js/net/src/evil.ts"
echo "// working-tree edit" >> "$T/moq/js/e2ee/src/group.ts"
if MOQ="$T/moq" "$S" >/dev/null 2>&1 && "$S" verify >/dev/null && [ ! -e "$HERE/../node_modules/@moq/net/src/evil.ts" ] && ! grep -q "working-tree edit" "$HERE/../node_modules/@moq/e2ee/src/group.ts"; then
  ok "moq untracked + modified working-tree files never enter (git archive of the pin)"
else bad "moq working tree leaked"; fi

f="$HERE/../node_modules/@moq/e2ee/src/key.ts"; cp "$f" "$T/key.bak"; echo "// tamper" >> "$f"
if "$S" verify >/dev/null 2>&1; then bad "installed byte tamper accepted by verify"; else ok "installed byte tamper rejected by verify"; fi
cp "$T/key.bak" "$f"; chmod 755 "$f"
if "$S" verify >/dev/null 2>&1; then bad "installed mode change accepted"; else ok "installed mode change rejected by verify"; fi
chmod 644 "$f"
ln -s /etc/hosts "$HERE/../node_modules/@moq/net/src/hosts.ts"
if "$S" verify >/dev/null 2>&1; then bad "installed symlink accepted"; else ok "installed symlink rejected by verify"; fi
rm "$HERE/../node_modules/@moq/net/src/hosts.ts"
"$S" verify >/dev/null && ok "restored tree verifies" || bad "restore"
exit $fail
