#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# add-call-e2ee C3 runtime packet R2: Linux distinct-identity custody of the call ingress listener.
#
#   sudo env PATH="$PATH" MIX_HOME="$HOME/.mix" scripts/c3/r2-linux-custody.sh OUT
#
# Controller = this root BEAM. Gateway and an unrelated principal = NUMERIC uid/gid pairs
# (R2_GW_UID/GID default 61001, R2_OTHER_UID/GID default 61002) applied per probe subprocess with
# `setpriv --reuid --regid --clear-groups`. The script REFUSES ids that this host assigns
# (getent), and creates or removes no account. Everything lives in a private /var/tmp tree, inside
# a new mount + network namespace (tmpfs over /tmp so the test app's fixed /tmp/mjolnir-test paths
# stay private; loopback only). No host service, firewall, account or global file is touched.
# The accepted macOS suite is NOT run as root (its permission-failure control requires a refused
# gid, which root never has). Deadlines: 900 s overall. Logs are sanitized and end in rc=.
set -euo pipefail

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="${1:?OUT directory required}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"

[ "$(uname -s)" = Linux ] || { echo "R2 needs Linux"; exit 2; }
[ "$(id -u)" = 0 ] || { echo "R2 needs root (controller identity, setpriv, namespaces)"; exit 2; }
for t in unshare setpriv timeout mix getent python3; do
  command -v "$t" > /dev/null || { echo "missing tool: $t"; exit 2; }
done
for b in native/target/debug/mjolnir-b3 native/target/debug/mjolnir-biscuit; do
  [ -x "$REPO/$b" ] || { echo "prebuild $b as the normal user first (test_helper would build it as root)"; exit 2; }
done

GW_UID="${R2_GW_UID:-61001}"; GW_GID="${R2_GW_GID:-$GW_UID}"
OT_UID="${R2_OTHER_UID:-61002}"; OT_GID="${R2_OTHER_GID:-$OT_UID}"
for u in "$GW_UID" "$OT_UID"; do
  getent passwd "$u" > /dev/null && { echo "REFUSED: uid $u is assigned on this host"; exit 3; }
done
for g in "$GW_GID" "$OT_GID"; do
  getent group "$g" > /dev/null && { echo "REFUSED: gid $g is assigned on this host"; exit 3; }
done

WORK="$(mktemp -d /var/tmp/c3-r2.XXXXXX)"
trap 'rm -rf "${WORK:?}"' EXIT
chmod 0755 "$WORK"
mkdir -m 0755 "$WORK/base" "$WORK/_build" "$WORK/home"
# The probe must be readable by the unprivileged ids; the repo may sit under a 0700 home.
install -m 0644 "$REPO/scripts/c3/uds-probe.py" "$WORK/uds-probe.py"
[ -d "$REPO/_build/test" ] && cp -a "$REPO/_build/test" "$WORK/_build/"

export R2_GW_UID="$GW_UID" R2_GW_GID="$GW_GID" R2_OTHER_UID="$OT_UID" R2_OTHER_GID="$OT_GID" \
  R2_BASE="$WORK/base" R2_SETPRIV="$(command -v setpriv)" R2_PYTHON="$(command -v python3)" \
  R2_PROBE="$WORK/uds-probe.py" MIX_BUILD_ROOT="$WORK/_build" MIX_ENV=test HOME="$WORK/home" REPO

sanitize() { sed -e "s#${REPO}#<repo>#g" -e "s#${WORK}#<tmp>#g"; }

set +e
timeout -k 15 900 unshare --mount --net --propagation private bash -euc '
  ip link set lo up 2> /dev/null || true
  mount -t tmpfs -o mode=1777 tmpfs /tmp
  if [ -d /var/lib/mjolnir/btrfs-test ]; then mount -t tmpfs -o mode=0755 tmpfs /var/lib/mjolnir/btrfs-test; fi
  cd "$REPO"
  exec mix test test/mjolnir/call_ingress_linux_custody_test.exs --include linux_custody --trace
' 2>&1 | sanitize | tee "$OUT/r2-run.log"
rc=${PIPESTATUS[0]}
set -e
echo "rc=$rc" | tee -a "$OUT/r2-run.log"
exit "$rc"
