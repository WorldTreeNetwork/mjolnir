#!/usr/bin/env bash
# Negative checks for the source gate and path normalizer. No cargo.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=source-gate.sh
source "$ROOT/source-gate.sh"

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

must_fail() {
  local label=$1
  shift
  if "$@"; then
    echo "accepted: $label" >&2
    exit 1
  fi
  echo "REFUSED $label"
}

# Unstaged Rust stays in the index tree and must still be refused.
mkdir -p "$TMP/moq/rs/moq-net/src"
git -C "$TMP/moq" init -q
echo 'fn main() {}' > "$TMP/moq/rs/moq-net/src/lib.rs"
git -C "$TMP/moq" add rs/moq-net/src/lib.rs
git -C "$TMP/moq" -c user.email=t@example.com -c user.name=t commit -q -m init
before=$(git -C "$TMP/moq" write-tree)
echo '// unstaged' >> "$TMP/moq/rs/moq-net/src/lib.rs"
after=$(git -C "$TMP/moq" write-tree)
if [ "$before" != "$after" ]; then
  echo "unstaged edit changed write-tree" >&2
  exit 1
fi
must_fail "unstaged rust" gate_moq_clean "$TMP/moq"

# Staged vendor and relay edits match neither consumed bytes nor HEAD.
for kind in vendor relay; do
  mkdir -p "$TMP/$kind"
  git -C "$TMP/$kind" init -q
  echo 'name = "x"' > "$TMP/$kind/Cargo.toml"
  git -C "$TMP/$kind" add Cargo.toml
  git -C "$TMP/$kind" -c user.email=t@example.com -c user.name=t commit -q -m init
  echo 'staged = true' >> "$TMP/$kind/Cargo.toml"
  git -C "$TMP/$kind" add Cargo.toml
  must_fail "staged $kind" gate_head_clean "$TMP/$kind"
done

# Untracked source is refused even when the index is unchanged.
echo 'fn extra() {}' > "$TMP/moq/rs/moq-net/src/extra.rs"
git -C "$TMP/moq" checkout -q -- rs/moq-net/src/lib.rs
must_fail "untracked source" gate_moq_clean "$TMP/moq"
rm -f "$TMP/moq/rs/moq-net/src/extra.rs"

# A clean tree materializes byte-for-byte.
clean=$(git -C "$TMP/moq" write-tree)
materialize_tree "$TMP/moq" "$clean" "$TMP/out"
echo "MATERIALIZE_OK $clean"

# Root contains /rs/ so a first-/rs/ cut would keep the wrong prefix.
python3 "$ROOT/graph_paths.py" --self-check "$TMP/rs/declared-moq" "$TMP/shift"
echo "SOURCE_GATE_CHECKS=0"
