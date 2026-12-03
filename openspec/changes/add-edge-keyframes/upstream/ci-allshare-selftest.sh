#!/bin/bash
# Local boundary checks. Does not call the real docker binary.
set -euo pipefail
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
# shellcheck disable=SC1091
source "$HERE/ci-allshare-run.sh"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

bash -n "$HERE/ci-allshare-run.sh"
bash -n "$HERE/ci-allshare-inner.sh"
python3 -m py_compile "$HERE/ci-allshare-argv.py"

fixture=$tmp/init.py
cat > "$fixture" <<'PY'
import asyncio
from pathlib import Path

async def virtiofsd(virtiofs_dir: Path, tag: str, source: Path, cache: str, flag: str):
    socket_path = virtiofs_dir / tag
    proc = await asyncio.create_subprocess_exec(
        "/nix/store/vm4ziscmwpi3bj0pb4irs1qyir3jggzd-virtiofsd-1.14.0/bin/virtiofsd",
        f"--socket-path={socket_path}",
        f"--shared-dir={source.resolve()}",
        f"--{flag}",
        "--inode-file-handles=never",
        "--sandbox=none",
        "--seccomp=none",
        f"--cache={cache}",
        "--no-announce-submounts",
        "--translate-uid=host:65534:0:1",
        "--translate-gid=host:65534:0:1",
    )
    return proc
PY
cat >> "$fixture" <<'PY'

async def amain():
    proc = await asyncio.create_subprocess_exec("qemu", close_fds=False)
    return proc
PY
got=$(python3 "$HERE/ci-allshare-argv.py" "$fixture")
test "$got" = "/nix/store/vm4ziscmwpi3bj0pb4irs1qyir3jggzd-virtiofsd-1.14.0/bin/virtiofsd"
printf '\n        *(["--inode-file-handles=never"] if tag == "nix-store" else []),\n' >> "$fixture"
if python3 "$HERE/ci-allshare-argv.py" "$fixture" >"$tmp/gated" 2>"$tmp/gated.err"; then
  echo "gated argv was accepted" >&2
  exit 1
fi

# Real patch and helper hashes, with a stand-in seccomp of the pinned bytes.
sec=$tmp/seccomp.json
cp "$HERE/seccomp-docker29.9.2-iouring.json" "$sec"
SECCOMP=$sec verify_hashes

bad=$tmp/bad-base
mkdir -p "$bad"
git -C "$bad" init -q
echo x > "$bad/flake.lock"
git -C "$bad" add flake.lock
git -C "$bad" -c user.email=t@example.com -c user.name=t commit -q -m t
if MOQ_BASE=$bad require_base >"$tmp/base.out" 2>"$tmp/base.err"; then
  echo "dirty-hash base was accepted" >&2
  exit 1
fi

STORE=$tmp/store
mkdir -p "$STORE"
echo keep > "$STORE/ci-handles-vm.log"
touch "$STORE/ci-allshare-launcher.log"
if require_store >"$tmp/store.out" 2>"$tmp/store.err"; then
  echo "existing allshare log was accepted" >&2
  exit 1
fi
rm "$STORE/ci-allshare-launcher.log"
require_store
test -f "$STORE/ci-handles-vm.log"

docker() {
  if [[ $1 == ps ]]; then
    if [[ -n ${FAKE_BUSY:-} ]]; then echo id; fi
    return 0
  fi
  if [[ $1 == run ]]; then
    printf '%s\n' "$*" > "$tmp/run"
    return 0
  fi
  if [[ $1 == wait ]]; then
    echo 9
    return 0
  fi
  if [[ $1 == kill || $1 == rm ]]; then
    echo "$*" >> "$tmp/cleanup"
    return 0
  fi
  return 0
}
export -f docker

if FAKE_BUSY=1 require_name_free >"$tmp/busy.out" 2>"$tmp/busy.err"; then
  echo "busy name was accepted" >&2
  exit 1
fi
test ! -e "$tmp/run"

verify_hashes() { :; }
require_base() { :; }
require_kvm() { :; }
require_store() { :; }
require_image() { :; }
stage_tree() { mkdir -p "$STAGED"; }
STAGED=$tmp/staged
set +e
ALLSHARE_RETURN=1 run_real >"$tmp/real.out" 2>"$tmp/real.err"
status=$?
set -e
test "$status" -eq 9
grep -q -- "--name ${NAME}" "$tmp/run"
grep -q -- "--device /dev/kvm" "$tmp/run"
grep -q -- "seccomp=" "$tmp/run"
grep -q -- "$IMAGE" "$tmp/run"
if grep -q -- '--privileged\|--cap-add' "$tmp/run"; then
  echo "run gained privileges" >&2
  exit 1
fi
grep -q "rm -f ${NAME}" "$tmp/cleanup"
if grep -q 'just ci' "$HERE/ci-allshare-inner.sh"; then
  echo "inner script calls full CI" >&2
  exit 1
fi
printf '%s\n' \
  /nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-run-virtiofsd-qemu-1.0-dist \
  /nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-run-virtiofsd-qemu-1.0 \
  | grep -E '/[0-9a-df-np-z]{32}-run-virtiofsd-qemu-1\.0$' > "$tmp/outs"
test "$(wc -l < "$tmp/outs")" -eq 1
grep -qxF /nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-run-virtiofsd-qemu-1.0 "$tmp/outs"
echo SELFTEST_OK
