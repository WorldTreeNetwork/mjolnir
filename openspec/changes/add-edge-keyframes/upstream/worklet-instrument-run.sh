#!/bin/sh
# Matched base/port controls, without installing dependencies or starting Nix.
# Usage: worklet-instrument-run.sh BASE PORT NEW_LOG_DIRECTORY
set -eu
here=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
exec python3 "$here/worklet-instrument-run.py" "$@"
