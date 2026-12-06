set -uo pipefail
RAW_DIR=/tmp/c5-r2-review/runner-probe
mkdir -p "$RAW_DIR"
failed=()
step() {
  local name=$1 summary=$2; shift 2
  local log="$RAW_DIR/$name.log"
  "$@" >"$log" 2>&1
  local rc=$?
  echo "$rc" >"$RAW_DIR/$name.rc"
  echo "# $name: rc=$rc"
  [ -n "$summary" ] && grep -E "$summary" "$log" || true
  grep -E '^\(fail\)|^not ok|^✖|^error:|Error:' "$log" | head -200 || true
  [ "$rc" -eq 0 ] || failed+=("$name(rc=$rc)")
  return 0
}

step arbitrary '' bash -c 'echo "(fail) arbitrary_non_X9_name"; echo "raw unfiltered detail"; exit 7'
step pipeline '' bash -o pipefail -c 'echo "not ok arbitrary_pipeline_name"; exit 9 | cat'
step later '' bash -c 'echo "later step ran"'
cat "$RAW_DIR/arbitrary.rc" "$RAW_DIR/pipeline.rc" "$RAW_DIR/later.rc"
printf '%s\n' "${failed[@]}"
[ ${#failed[@]} -eq 0 ] || exit 1
