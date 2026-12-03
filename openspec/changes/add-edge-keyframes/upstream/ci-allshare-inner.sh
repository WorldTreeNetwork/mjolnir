#!/bin/bash
# Inside the owned container only. No full CI. No capability change.
# Logs are new files on the mounted store. Exit status is the failing phase.
set -eu
echo "INNER_START $(date -u +%Y-%m-%dT%H:%M:%SZ)"
test -x /opt/ci-allshare-argv.py
export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y ca-certificates git patch python3
export PATH="/usr/bin:/bin:$PATH"
export SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt
export NIX_SSL_CERT_FILE="$SSL_CERT_FILE"
export GIT_SSL_CAINFO="$SSL_CERT_FILE"
mkdir -p /etc/nix
printf "build-users-group =\nextra-experimental-features = nix-command flakes\nssl-cert-file = %s\n" "$SSL_CERT_FILE" > /etc/nix/nix.conf
export HOME=/nix/home USER=root
# shellcheck disable=SC1091
. "$HOME/.nix-profile/etc/profile.d/nix.sh"
export PATH="/usr/bin:/bin:$HOME/.nix-profile/bin:$PATH"
rm -rf /nix/src
mkdir -p /nix/src
cp -a --no-preserve=ownership /moq/. /nix/src/
cd /nix/src
echo "TREE $(git rev-parse HEAD) $(git rev-parse 'HEAD^{tree}')"
nix --version
launcher_log=/nix/ci-allshare-launcher.log
startup_log=/nix/ci-allshare-startup.log
vm_log=/nix/ci-allshare-vm.log
for f in "$launcher_log" "$startup_log" "$vm_log"; do
  if [[ -e "$f" ]]; then
    echo "refusing to append $f" >&2
    exit 2
  fi
done

{
  echo "LAUNCHER_START $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  check=$(nix path-info --derivation --accept-flake-config .#checks.x86_64-linux.github-runner-vm)
  mapfile -t launchers < <(nix path-info --recursive --derivation --accept-flake-config .#checks.x86_64-linux.github-runner-vm | grep -E '/[0-9a-df-np-z]{32}-run-virtiofsd-qemu-1\.0\.drv$' || true)
  echo "CHECK_DRV $check"
  echo "LAUNCHER_COUNT ${#launchers[@]}"
  printf '%s\n' "${launchers[@]}"
  if [[ ${#launchers[@]} -ne 1 ]]; then
    echo "expected exactly one run-virtiofsd-qemu-1.0 derivation" >&2
    exit 1
  fi
  set +e
  timeout 600 nix build --no-link --print-out-paths -L "${launchers[0]}^*" > /tmp/launcher-out
  status=$?
  set -e
  echo "LAUNCHER_BUILD status=$status"
  if [[ $status -ne 0 ]]; then
    exit "$status"
  fi
  mapfile -t outs < /tmp/launcher-out
  mapfile -t mains < <(printf '%s\n' "${outs[@]}" | grep -E '/[0-9a-df-np-z]{32}-run-virtiofsd-qemu-1\.0$' || true)
  if [[ ${#mains[@]} -ne 1 ]]; then
    echo "expected one run-virtiofsd-qemu-1.0 output" >&2
    printf '%s\n' "${outs[@]}"
    exit 1
  fi
  printf '%s\n' "${mains[0]}" > /tmp/launcher-out
  mapfile -t inits < <(find "${mains[0]}" -path '*/run_virtiofsd_qemu/__init__.py' -type f)
  if [[ ${#inits[@]} -ne 1 ]]; then
    echo "expected one installed __init__.py" >&2
    printf '%s\n' "${inits[@]}"
    exit 1
  fi
  binary=$(python3 /opt/ci-allshare-argv.py "${inits[0]}")
  echo "VIRTIOFSD $binary"
  echo "VIRTIOFSD_SHA256 $(sha256sum "$binary" | cut -d' ' -f1)"
  got=$(sha256sum "$binary" | cut -d' ' -f1)
  if [[ "$got" != b46a452f284353694b16406e5238c80e6ba95f33a8f1a5cb14ad10914b7de4e7 ]]; then
    echo "virtiofsd binary hash drift" >&2
    exit 1
  fi
  echo "ARGV_OK nix-store readonly always; xchg writeback auto; shared writeback auto"
} > "$launcher_log" 2>&1

run_one() {
  local tag="$1" flag="$2" cache="$3" source="$4"
  local sock="/nix/allshare-run/${tag}.sock"
  local pid
  "$binary" \
    "--socket-path=${sock}" \
    "--shared-dir=${source}" \
    "--${flag}" \
    "--inode-file-handles=never" \
    "--sandbox=none" \
    "--seccomp=none" \
    "--cache=${cache}" \
    "--no-announce-submounts" \
    "--translate-uid=host:65534:0:1" \
    "--translate-gid=host:65534:0:1" &
  pid=$!
  echo "$pid" > "/nix/allshare-run/${tag}.pid"
  python3 - "$sock" "$pid" <<'PY'
import os, socket, sys, time
sock, pid = sys.argv[1], int(sys.argv[2])
deadline = time.time() + 10
while not os.path.exists(sock):
    if time.time() > deadline:
        sys.exit("socket missing")
    try:
        os.kill(pid, 0)
    except OSError:
        sys.exit("virtiofsd exited before the socket existed")
    time.sleep(0.05)
held = socket.socket(socket.AF_UNIX)
held.connect(sock)
time.sleep(1)
os.kill(pid, 0)
print("HELD", sock)
held.close()
PY
  echo "HELD_OK $tag pid=$pid"
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
}

{
  echo "STARTUP_START $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  rm -rf /nix/allshare-run
  mkdir -m 0700 -p /nix/allshare-run/xchg /nix/allshare-run/shared
  binary=$(python3 /opt/ci-allshare-argv.py "$(find "$(cat /tmp/launcher-out)" -path '*/run_virtiofsd_qemu/__init__.py' -type f)")
  set +e
  (
    set -e
    run_one nix-store readonly always /nix/store
    run_one xchg writeback auto /nix/allshare-run/xchg
    run_one shared writeback auto /nix/allshare-run/shared
  ) &
  startup_pid=$!
  (
    sleep 30
    kill "$startup_pid" 2>/dev/null || true
  ) &
  killer_pid=$!
  wait "$startup_pid"
  status=$?
  kill "$killer_pid" 2>/dev/null || true
  wait "$killer_pid" 2>/dev/null || true
  set -e
  echo "STARTUP_STATUS $status"
  if [[ -d /nix/allshare-run ]]; then
    for pidfile in /nix/allshare-run/*.pid; do
      [[ -f "$pidfile" ]] || continue
      pid=$(cat "$pidfile")
      kill "$pid" 2>/dev/null || true
    done
  fi
  if [[ $status -ne 0 ]]; then
    exit "$status"
  fi
} > "$startup_log" 2>&1

{
  echo "VM_START $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "PASS_MEANS nix build exit 0, which runs the guest assertions in github-runner-vm"
  set +e
  timeout 1500 nix build --accept-flake-config --no-link -L .#checks.x86_64-linux.github-runner-vm
  status=$?
  set -e
  echo "VM_STATUS $status $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  exit "$status"
} > "$vm_log" 2>&1
