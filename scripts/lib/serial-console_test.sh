#!/bin/bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=serial-console.sh
source "$ROOT/serial-console.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

install_serial_console "$tmp/masked"
[[ "$(readlink "$tmp/masked/etc/systemd/system/serial-getty@ttyS0.service")" == "/dev/null" ]]
[[ ! -e "$tmp/masked/etc/systemd/system/serial-getty@ttyS0.service.d/autologin.conf" ]]

MJOLNIR_SERIAL_CONSOLE=1 install_serial_console "$tmp/optin"
[[ -f "$tmp/optin/etc/systemd/system/serial-getty@ttyS0.service.d/autologin.conf" ]]
[[ ! -L "$tmp/optin/etc/systemd/system/serial-getty@ttyS0.service" ]]
grep -q 'agetty --autologin root' "$tmp/optin/etc/systemd/system/serial-getty@ttyS0.service.d/autologin.conf"
echo "serial-console_test ok"
