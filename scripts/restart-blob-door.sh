#!/usr/bin/env bash
# Restart mjolnir-blob-door, wait for /health, and restore BIN.previous if the
# new binary never answers. The door scans its whole cache before it binds, so
# a healthy start takes several seconds (7 s with 40,000 files).
#
# Usage: restart-blob-door.sh BIN HEALTH_URL
set -euo pipefail
BIN="${1:?door binary path required}"
URL="${2:?health URL required}"
UNIT=mjolnir-blob-door
WAIT="${BLOB_DOOR_START_WAIT:-60}"

healthy() {
    local _
    for _ in $(seq 1 "$WAIT"); do
        # Both: a foreign listener must not pass for a crashed door.
        if systemctl is-active --quiet "$UNIT" && curl -fsS -m 2 "$URL" >/dev/null 2>&1; then
            return 0
        fi
        sleep 1
    done
    return 1
}

if systemctl restart "$UNIT" && healthy; then
    echo "blob door healthy"
    exit 0
fi

echo "Error: blob door not healthy after ${WAIT}s" >&2
if [[ ! -s "$BIN.previous" ]]; then
    echo "Error: no previous binary to restore" >&2
    exit 1
fi
install -m 0755 "$BIN.previous" "$BIN.next"
mv -f "$BIN.next" "$BIN"
systemctl reset-failed "$UNIT" || true
if systemctl restart "$UNIT" && healthy; then
    echo "Error: restored the previous blob door binary, which is healthy" >&2
else
    echo "Error: the previous blob door binary is not healthy either" >&2
fi
exit 1
