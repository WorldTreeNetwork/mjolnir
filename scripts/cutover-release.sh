#!/usr/bin/env bash
# Activate a complete versioned release, with guest continuity and rollback.
set -euo pipefail
ROOT="${1:-${MJOLNIR_CODE:-}}"
[[ -n "$ROOT" ]] || { echo 'Usage: cutover-release.sh /opt/mjolnir-releases/<release> [--expect-call-build <id> --expect-call-provenance <sha256>]' >&2; exit 1; }
# The expectations pin the call page the deployer verified; activation refuses another one.
exec python3 "$(dirname "$0")/release_control.py" activate "$ROOT" "${@:2}"
