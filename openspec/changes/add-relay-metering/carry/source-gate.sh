# Materialize declared git trees into a fresh directory.
# Sourced by the consumer, loopback, and WebTransport scripts.
# A dirty working file is refused before anything is copied.

gate_die() {
  echo "$*" >&2
  false
}

gate_prefix() {
  local dir=$1
  local top prefix
  top=$(git -C "$dir" rev-parse --show-toplevel)
  prefix=$(git -C "$dir" rev-parse --show-prefix)
  prefix=${prefix%/}
  GATE_TOP=$top
  GATE_PREFIX=$prefix
}

gate_tree() {
  gate_prefix "$1"
  if [ -z "$GATE_PREFIX" ]; then
    git -C "$GATE_TOP" rev-parse 'HEAD^{tree}'
  else
    git -C "$GATE_TOP" rev-parse "HEAD:$GATE_PREFIX"
  fi
}

# Working tree matches the index. Untracked source is refused.
# Staged content is the declared moq tree, so index-versus-HEAD is allowed.
gate_moq_clean() {
  local dir=$1
  if ! git -C "$dir" diff --quiet; then
    git -C "$dir" diff --name-only >&2
    gate_die "moq working tree differs from the index" || return
  fi
  local others
  others=$(git -C "$dir" ls-files --others --exclude-standard)
  if [ -n "$others" ]; then
    printf '%s\n' "$others" >&2
    gate_die "moq has untracked source" || return
  fi
}

# HEAD is the declared relay or vendor tree. Staged, unstaged, and untracked refuse.
gate_head_clean() {
  local dir=$1
  gate_prefix "$dir"
  local pathspec=()
  if [ -n "$GATE_PREFIX" ]; then
    pathspec=("$GATE_PREFIX")
  fi
  if ! git -C "$GATE_TOP" diff --quiet -- "${pathspec[@]}"; then
    gate_die "unstaged source in $dir" || return
  fi
  if ! git -C "$GATE_TOP" diff --cached --quiet -- "${pathspec[@]}"; then
    gate_die "staged source in $dir" || return
  fi
  local others
  if [ -n "$GATE_PREFIX" ]; then
    others=$(git -C "$GATE_TOP" ls-files --others --exclude-standard -- "$GATE_PREFIX")
  else
    others=$(git -C "$GATE_TOP" ls-files --others --exclude-standard)
  fi
  if [ -n "$others" ]; then
    printf '%s\n' "$others" >&2
    gate_die "untracked source in $dir" || return
  fi
}

verify_tree() {
  local repo=$1 tree=$2 dest=$3
  local mode type hash path got
  while read -r mode type hash path; do
    [ "$type" = "blob" ] || continue
    if [ ! -f "$dest/$path" ]; then
      gate_die "materialized tree missing $path" || return
    fi
    got=$(git -C "$repo" hash-object --no-filters "$dest/$path")
    if [ "$got" != "$hash" ]; then
      gate_die "materialized $path is $got, tree has $hash" || return
    fi
  done < <(git -C "$repo" ls-tree -r "$tree")
  local extra
  extra=$(
    cd "$dest" && find . -type f -print | sed 's|^\./||' | sort
  )
  local listed
  listed=$(git -C "$repo" ls-tree -r --name-only "$tree" | sort)
  local stray
  stray=$(comm -13 <(printf '%s\n' "$listed") <(printf '%s\n' "$extra"))
  if [ -n "$stray" ]; then
    printf '%s\n' "$stray" >&2
    gate_die "materialized tree has files the declared tree does not" || return
  fi
}

materialize_tree() {
  local repo=$1 tree=$2 dest=$3
  mkdir -p "$dest"
  git -C "$repo" archive --format=tar "$tree" | tar -C "$dest" -xf -
  verify_tree "$repo" "$tree" "$dest" || return
}

# Sets MOQ_CONSUMED, RELAY_CONSUMED, VENDOR_CONSUMED.
materialize_declared() {
  local moq=$1 relay=$2 vendor=$3 shift=$4
  local expect_moq=$5 expect_relay=$6 expect_vendor=$7
  gate_moq_clean "$moq"
  gate_head_clean "$relay"
  gate_head_clean "$vendor"
  local moq_tree relay_tree vendor_tree
  moq_tree=$(git -C "$moq" write-tree)
  relay_tree=$(gate_tree "$relay")
  vendor_tree=$(gate_tree "$vendor")
  if [ "$moq_tree" != "$expect_moq" ] || [ "$relay_tree" != "$expect_relay" ] || [ "$vendor_tree" != "$expect_vendor" ]; then
    gate_die "input trees moq=$moq_tree relay=$relay_tree vendor=$vendor_tree" || return
  fi
  local moq_repo relay_repo vendor_repo
  moq_repo=$(git -C "$moq" rev-parse --show-toplevel)
  gate_prefix "$relay"
  relay_repo=$GATE_TOP
  gate_prefix "$vendor"
  vendor_repo=$GATE_TOP
  materialize_tree "$moq_repo" "$moq_tree" "$shift/inputs/moq"
  materialize_tree "$relay_repo" "$relay_tree" "$shift/native/mjolnir_relay"
  materialize_tree "$vendor_repo" "$vendor_tree" "$shift/native/vendor/moq-webrtc"
  MOQ_CONSUMED=$shift/inputs/moq
  RELAY_CONSUMED=$shift/native/mjolnir_relay
  VENDOR_CONSUMED=$shift/native/vendor/moq-webrtc
}
