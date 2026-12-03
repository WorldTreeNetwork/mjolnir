#!/bin/bash
# serial-getty@ttyS0 waits up to 90s for a device Cloud Hypervisor does not
# attach on snapshot resume (mjolnir-606w). Image builds mask it. Set
# MJOLNIR_SERIAL_CONSOLE=1 to enable the autologin getty for debugging.
install_serial_console() {
  local root="$1"
  local unit_dir="$root/etc/systemd/system"
  local unit="$unit_dir/serial-getty@ttyS0.service"
  local wants="$unit_dir/getty.target.wants/serial-getty@ttyS0.service"
  mkdir -p "$unit_dir"
  if [[ "${MJOLNIR_SERIAL_CONSOLE:-0}" == "1" ]]; then
    rm -f "$unit"
    mkdir -p "$unit_dir/serial-getty@ttyS0.service.d"
    cat > "$unit_dir/serial-getty@ttyS0.service.d/autologin.conf" << 'EOF'
[Service]
ExecStart=
ExecStart=-/sbin/agetty --autologin root --noclear %I 115200 linux
EOF
    mkdir -p "$unit_dir/getty.target.wants"
    ln -sfn /lib/systemd/system/serial-getty@.service "$wants"
  else
    rm -rf "$unit_dir/serial-getty@ttyS0.service.d"
    rm -f "$wants"
    ln -sfn /dev/null "$unit"
  fi
}
