#!/bin/bash
# Install mjolnir-blob-door on the Linux host. Does NOT restart Elixir.
#
# Usage (on the Mjolnir host, as root):
#   sudo bash scripts/install-blob-door.sh
#
# Binds 10.200.0.1:7222. Creates a B2 application key (read/write, not
# delete) if /etc/mjolnir/blob-door.env is missing, using the host's
# rclone b2 remote. Never prints secrets.

set -euo pipefail

ROOT="${MJOLNIR_CODE:-/opt/mjolnir}"
NATIVE="$ROOT/native"
BIN_DIR="$ROOT/bin"
BIN_DST="$BIN_DIR/mjolnir-blob-door"
B3_DST="$BIN_DIR/mjolnir-b3"
UNIT_DST="/etc/systemd/system/mjolnir-blob-door.service"
ENV_DST="/etc/mjolnir/blob-door.env"
HOST_IP="${MJOLNIR_HOST_API_IP:-10.200.0.1}"
VM_SUBNET="${MJOLNIR_VM_SUBNET:-10.192.0.0/10}"
BUCKET="${B2_BUCKET:-mjolnir-blobs}"
CACHE_DIR="${BLOB_DOOR_CACHE_DIR:-/var/lib/mjolnir/blobs}"
CACHE_BYTES="${BLOB_DOOR_CACHE_BYTES:-68719476736}"
MAX_BYTES="${BLOB_DOOR_MAX_BYTES:-1099511627776}"
BTRFS_ROOT="${MJOLNIR_BTRFS_ROOT:-/var/lib/mjolnir/btrfs}"
LEGACY_CACHE_DIR="/var/lib/mjolnir/btrfs/@blobs"

if [[ $EUID -ne 0 ]]; then
    echo "Error: run as root" >&2
    exit 1
fi

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bash "$HERE/ensure-host-api-addr.sh" --install-unit

echo "=== Building mjolnir-blob-door ==="
if [[ -n "${MJOLNIR_CARGO:-}" ]]; then
    CARGO="$MJOLNIR_CARGO"
else
    export PATH="${HOME}/.cargo/bin:/root/.cargo/bin:${PATH}"
    if [[ "${1:-}" != "--install-only" ]] && ! command -v cargo >/dev/null; then
        echo "Error: cargo not on PATH (looked in ~/.cargo/bin)" >&2
        exit 1
    fi
    CARGO=cargo
fi
cd "$NATIVE"
# Linux host; crate does not need recrypt-core.
# A failed build stops here, before any install or systemctl stop.
if [[ "${1:-}" != "--install-only" ]]; then
    "$CARGO" build -p mjolnir-blob-door --release --locked
fi
install -d "$BIN_DIR"
# Kept so restart-blob-door.sh can put it back if the new one is not healthy.
if [[ -s "$BIN_DST" ]]; then
    install -m 0755 "$BIN_DST" "$BIN_DST.previous"
fi
install -m 0755 "$NATIVE/target/release/mjolnir-blob-door" "$BIN_DST"
install -m 0755 "$NATIVE/target/release/mjolnir-b3" "$B3_DST"
if [[ ! -s "$BIN_DST" || ! -s "$B3_DST" ]]; then
    echo "Error: blob door install did not leave binaries at $BIN_DIR; not stopping" >&2
    exit 1
fi
install -m 0644 "$ROOT/systemd/mjolnir-blob-door.service" "$UNIT_DST"

# Cache must not resolve under btrfs_root. Snapshots of that volume pin CoW
# extents; LRU then cannot free space and the disk fills monotonically.
# realpath -m resolves existing symlinks without creating the requested path.
resolve_and_refuse_btrfs_cache() {
    local resolved_cache resolved_btrfs
    resolved_cache="$(realpath -m -- "$CACHE_DIR")"
    resolved_btrfs="$(realpath -m -- "$BTRFS_ROOT")"
    case "$resolved_cache" in
        "$resolved_btrfs"|"$resolved_btrfs"/*)
            echo "Error: BLOB_DOOR_CACHE_DIR=$CACHE_DIR resolves under btrfs_root ($resolved_btrfs)" >&2
            exit 1
            ;;
    esac
    CACHE_DIR="$resolved_cache"
    BTRFS_ROOT="$resolved_btrfs"
}

configure_systemd_cache_path() {
    local override_dir="/etc/systemd/system/mjolnir-blob-door.service.d"
    mkdir -p "$override_dir"
    {
        echo '[Service]'
        echo 'ReadWritePaths='
        printf 'ReadWritePaths=%s\n' "$CACHE_DIR"
    } > "$override_dir/cache-path.conf"
}

ensure_cache_dir() {
    mkdir -p "$CACHE_DIR/objects" "$CACHE_DIR/incoming"
    chmod 700 "$CACHE_DIR"
}

migrate_legacy_cache() {
    if [[ ! -d "$LEGACY_CACHE_DIR" ]]; then
        return 0
    fi
    if [[ "$CACHE_DIR" == "$LEGACY_CACHE_DIR" ]]; then
        return 0
    fi
    echo "=== Migrating blob cache off btrfs_root ($LEGACY_CACHE_DIR -> $CACHE_DIR) ==="
    mkdir -p "$CACHE_DIR/objects" "$CACHE_DIR/incoming"
    if command -v rsync >/dev/null; then
        rsync -a "$LEGACY_CACHE_DIR/" "$CACHE_DIR/"
    else
        cp -a "$LEGACY_CACHE_DIR/." "$CACHE_DIR/"
    fi
}

remove_legacy_cache() {
    if [[ ! -e "$LEGACY_CACHE_DIR" ]]; then
        return 0
    fi
    if [[ "$CACHE_DIR" == "$LEGACY_CACHE_DIR" ]]; then
        return 0
    fi
    echo "=== Removing legacy cache on btrfs_root $LEGACY_CACHE_DIR ==="
    if btrfs subvolume show "$LEGACY_CACHE_DIR" >/dev/null 2>&1; then
        btrfs subvolume delete "$LEGACY_CACHE_DIR"
    else
        rm -rf "$LEGACY_CACHE_DIR"
    fi
}

rewrite_env_key() {
    local file="$1" key="$2" value="$3"
    if grep -q "^${key}=" "$file" 2>/dev/null; then
        sed -i "s|^${key}=.*|${key}=${value}|" "$file"
    else
        echo "${key}=${value}" >> "$file"
    fi
}

ensure_env_key() {
    local file="$1" key="$2" value="$3"
    if grep -q "^${key}=" "$file" 2>/dev/null; then
        if [[ "$key" == "BLOB_DOOR_MAX_BYTES" ]]; then
            local cur
            cur="$(grep "^${key}=" "$file" | head -1 | cut -d= -f2-)"
            if [[ "$cur" == "67108864" ]]; then
                sed -i "s|^${key}=.*|${key}=${value}|" "$file"
            fi
        fi
    else
        echo "${key}=${value}" >> "$file"
    fi
}

provision_env() {
    if [[ -f "$ENV_DST" ]]; then
        echo "Keeping existing $ENV_DST"
        return 0
    fi

    local rclone_conf="${RCLONE_CONFIG:-/root/.config/rclone/rclone.conf}"
    if [[ ! -f "$rclone_conf" ]]; then
        echo "Error: $ENV_DST missing and no rclone.conf to mint a B2 key from" >&2
        exit 1
    fi

    echo "=== Provisioning B2 application key (no delete) into $ENV_DST ==="
    umask 077
    mkdir -p /etc/mjolnir
    python3 - "$rclone_conf" "$BUCKET" "$ENV_DST" "$HOST_IP" "$MAX_BYTES" "$CACHE_DIR" "$CACHE_BYTES" << 'PY'
import configparser, json, os, ssl, sys, urllib.request, urllib.error, base64

conf, bucket, dest, host_ip, max_bytes, cache_dir, cache_bytes = sys.argv[1:8]
cp = configparser.ConfigParser()
cp.read(conf)
if "b2" not in cp:
    sys.exit("rclone.conf has no [b2] remote")
account = cp["b2"]["account"]
key = cp["b2"]["key"]

ctx = ssl.create_default_context()

def post(url, payload, auth=None, token=None):
    data = json.dumps(payload).encode() if payload is not None else b""
    req = urllib.request.Request(url, data=data, method="POST")
    req.add_header("Content-Type", "application/json")
    if auth:
        req.add_header("Authorization", "Basic " + base64.b64encode(auth).decode())
    if token:
        req.add_header("Authorization", token)
    with urllib.request.urlopen(req, context=ctx) as resp:
        return json.load(resp)

req = urllib.request.Request("https://api.backblazeb2.com/b2api/v2/b2_authorize_account")
req.add_header("Authorization", "Basic " + base64.b64encode(f"{account}:{key}".encode()).decode())
with urllib.request.urlopen(req, context=ctx) as resp:
    auth = json.load(resp)
allowed = auth.get("allowed") or {}
# rclone b2 key is scoped to mimir-backups and cannot list/create buckets
# or mint a child key. Reuse it; the door has no DELETE route.
bucket = allowed.get("bucketName") or bucket
s3_ep = "https://s3.us-west-004.backblazeb2.com"
body = f"""# generated by scripts/install-blob-door.sh — never copy into a guest
BLOB_DOOR_BIND={host_ip}:7222
BLOB_DOOR_ALLOW_NONLOCAL=1
BLOB_DOOR_BACKEND=b2
BLOB_DOOR_MAX_BYTES={max_bytes}
BLOB_DOOR_CACHE_DIR={cache_dir}
BLOB_DOOR_CACHE_BYTES={cache_bytes}

B2_ENDPOINT={s3_ep}
B2_REGION=us-west-004
B2_BUCKET={bucket}
B2_KEY_ID={account}
B2_APPLICATION_KEY={key}
"""
tmp = dest + ".tmp"
with open(tmp, "w") as f:
    f.write(body)
os.chmod(tmp, 0o600)
os.replace(tmp, dest)
print("wrote", dest, "bucket", bucket, file=sys.stderr)
PY
}

resolve_and_refuse_btrfs_cache
provision_env
ensure_cache_dir
configure_systemd_cache_path
# Stop only after the unit path already holds the new non-empty binary.
if [[ ! -s "$BIN_DST" || ! -s "$B3_DST" ]]; then
    echo "Error: refusing to stop mjolnir-blob-door; replacement binary is missing" >&2
    exit 1
fi
if systemctl is-active --quiet mjolnir-blob-door 2>/dev/null; then
    systemctl stop mjolnir-blob-door
fi
migrate_legacy_cache
rewrite_env_key "$ENV_DST" BLOB_DOOR_CACHE_DIR "$CACHE_DIR"
ensure_env_key "$ENV_DST" BLOB_DOOR_CACHE_BYTES "$CACHE_BYTES"
ensure_env_key "$ENV_DST" BLOB_DOOR_MAX_BYTES "$MAX_BYTES"

echo "=== INPUT allow TAP → ${HOST_IP}:7222 ==="
if command -v ufw >/dev/null && ufw status 2>/dev/null | grep -qi '^Status: active'; then
    if ! ufw status | grep -q "${HOST_IP} 7222"; then
        ufw allow proto tcp from "$VM_SUBNET" to "$HOST_IP" port 7222 comment 'VMs to blob door'
    fi
else
    if ! iptables -C INPUT -p tcp -s "$VM_SUBNET" -d "$HOST_IP" --dport 7222 -j ACCEPT 2>/dev/null; then
        iptables -A INPUT -p tcp -s "$VM_SUBNET" -d "$HOST_IP" --dport 7222 -j ACCEPT
    fi
fi

echo "=== systemd restart door (Elixir untouched) ==="
if [[ ! -s "$BIN_DST" || ! -s "$B3_DST" ]]; then
    echo "Error: not restarting mjolnir-blob-door; $BIN_DST is missing" >&2
    exit 1
fi
systemctl daemon-reload
systemctl enable mjolnir-blob-door
# enable --now will not pick up a replaced binary if the unit is already active
bash "$HERE/restart-blob-door.sh" "$BIN_DST" "http://${HOST_IP}:7222/health"
ss -lntp | grep 7222 || true
remove_legacy_cache
echo "=== blob door installed ==="
