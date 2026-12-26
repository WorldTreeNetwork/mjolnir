#!/usr/bin/env bash
# The one supported way to turn the call origin on or off, or to change its settings.
#
#   call-origin.sh check                    is the current state safe to restart and deploy onto?
#   call-origin.sh check --origin ... (as enable)     would enable succeed? Changes nothing.
#   call-origin.sh enable --origin https://<call-host> --relays https://<relay>:443 \
#        --group <gid> --build-id <build> --provenance-sha256 <digest>
#   call-origin.sh disable                  also the recovery command when the controller is down
#
# Never edit MJOLNIR_CALL_* in /etc/mjolnir/env by hand: a typo there stops the controller, and
# the automatic rollback reads the same file. This validates a proposed copy with the installed
# release's own startup checks first, installs it atomically, restarts, waits for real health and
# puts the previous settings back if health is not reached. docs/runbooks/call-page-ingress.md.
set -euo pipefail
exec python3 "$(dirname "$0")/release_control.py" call-origin "$@"
