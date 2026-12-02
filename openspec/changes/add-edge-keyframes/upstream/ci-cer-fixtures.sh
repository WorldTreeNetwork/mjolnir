#!/bin/bash
# Certificate topology fixtures for the overlay's shell, not a Nix build.
# Each case checks copied bytes, external-certificate append order, and
# that the input certificate's hash and mode stay unchanged.
set -eu
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
input_bytes=$'CERT-BYTES\n'
append_bytes=$'EXTERNAL-CER\n'
printf '%s' "$input_bytes" > "$root/input.cer"
chmod 444 "$root/input.cer"
input_hash=$(sha256sum "$root/input.cer" | awk '{print $1}')
input_mode=$(stat -c %a "$root/input.cer")
printf '%s' "$append_bytes" > "$root/extra.ko.cer"
run_case() {
  name=$1
  kind=$2
  dir=$root/$name
  mkdir -p "$dir"
  printf 'kernel/a.ko\n' > "$dir/modules.order"
  printf 'kernel/a.ko:\n%s\n' "$root/extra.ko.cer" > "$dir/modules.dep"
  case $kind in
    regular)
      printf '%s' "$input_bytes" > "$dir/modules.cer"
      ;;
    symlink)
      ln -s "$root/input.cer" "$dir/modules.cer"
      ;;
    hardlink)
      ln "$root/input.cer" "$dir/modules.cer"
      ;;
  esac
  before_inode=$(stat -c %i "$root/input.cer")
  (
    cd "$dir"
    cert=$(readlink -f -- modules.cer)
    cert_tmp=$(mktemp ./modules.cer.moq-XXXXXX)
    cp --no-preserve=mode,ownership -- "$cert" "$cert_tmp"
    mv -f -- "$cert_tmp" modules.cer
    sed "1,$(wc -l < modules.order)d; s/\\.ko.*/.ko.cer/" modules.dep | xargs -d'\n' cat >> modules.cer
  )
  after_hash=$(sha256sum "$root/input.cer" | awk '{print $1}')
  after_mode=$(stat -c %a "$root/input.cer")
  after_inode=$(stat -c %i "$root/input.cer")
  printf '%s%s' "$input_bytes" "$append_bytes" > "$dir/expected.cer"
  python3 - "$name" "$kind" "$dir/modules.cer" "$dir/expected.cer" "$input_hash" "$after_hash" "$input_mode" "$after_mode" "$before_inode" "$after_inode" <<'PY'
import json, os, pathlib, sys
name, kind, out, expected, h0, h1, m0, m1, i0, i1 = sys.argv[1:]
same = pathlib.Path(out).read_bytes() == pathlib.Path(expected).read_bytes()
print(json.dumps({
    "case": name,
    "kind": kind,
    "bytes_ok": same,
    "input_hash_unchanged": h0 == h1,
    "input_mode_unchanged": m0 == m1,
    "input_inode_unchanged": i0 == i1,
    "output_is_regular": os.path.isfile(out) and not os.path.islink(out),
}))
regular = os.path.isfile(out) and not os.path.islink(out)
if not same or h0 != h1 or m0 != m1 or i0 != i1 or not regular:
    raise SystemExit(1)
PY
}
run_case regular regular
run_case symlink symlink
run_case hardlink hardlink
