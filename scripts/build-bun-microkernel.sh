#!/bin/bash
set -euo pipefail

# Build the declared `bun-microkernel` catalog base: one immutable pin per Bun release
# listed below, then move the alias to the pin with the newest listed Bun.
#
# Usage: sudo bash scripts/build-bun-microkernel.sh            (or: just build-bun-microkernel)
#
# Output, under <btrfs root>/@base/ (default /var/lib/mjolnir/btrfs/@base):
#   bun-microkernel-<bun>-<YYYYMMDD>/             read-only btrfs subvolume, the guest tree
#   bun-microkernel-<bun>-<YYYYMMDD>.guest.json   kind, versions, commit, kernel manifest
#   bun-microkernel -> <newest pin>               alias (symlink, moved atomically)
#   bun-microkernel.guest.json -> <pin>.guest.json
#
# The host kernel lives in <btrfs root>/@kernels/<pin>/.
# The host needs Python 3.11+; the builder also needs the upstream Linux build tools.
# The tree is never booted directly: the deploy builder and `mj spawn` pack it with an
# app into an ext4 image (Mjolnir.BunMicrokernel.Image). See ADR 0009 and
# openspec/changes/add-bun-microkernel-guest/interfaces.md.
#
# A pin is never overwritten. When a pin of the same name exists the recipe skips it and
# exits 0. To rebuild during development, either
#   - add a suffix:  sudo BUN_MK_PIN_SUFFIX=-r2 bash scripts/build-bun-microkernel.sh
#     (pin bun-microkernel-1.4.5-20261208-r2; the alias moves to it), or
#   - delete the pin by hand when no release records it:
#       btrfs subvolume delete @base/<pin> && rm @base/<pin>.guest.json
#
# Environment:
#   MJOLNIR_BTRFS_ROOT  btrfs root (default /var/lib/mjolnir/btrfs)
#   BUN_MK_REPO         bun-microkernel git repo: a local checkout or a URL. Default: the
#                       sibling checkout ../bun-microkernel when present, else GitHub.
#   BUN_MK_LINUX_REPO   optional git mirror containing the pinned Linux source
#   BUN_MK_PIN_SUFFIX   appended to every pin name built by this run, e.g. -r2
#   BUN_CACHE_DIR       download cache (default /var/cache/mjolnir-bun-microkernel)
#   CARGO_TARGET_DIR    honoured for the boot-agent build
#
# Build steps (git, musl-gcc, cargo) run as $SUDO_USER when the recipe runs under sudo,
# so the invoking user's toolchain and cargo cache are used. Everything written into
# @base is root-owned.

# --- Pins (edit by hand) -----------------------------------------------------------

# bun-microkernel commit: /init source and the kernel initcall_blacklist.
BUN_MK_COMMIT="a669167087fe1d950176a054dd88e5e6b8991aef"

# Bun releases, one pin per entry: "<version> <sha256 of bun-linux-x64.zip>".
# Add a version only after it passes bun-microkernel's loop; remove it when no
# release uses it. The SHA-256 is checked against the release's SHASUMS256.txt
# when the entry is added, and against the download on every run.
BUN_RELEASES=(
    "1.4.5 94559b3b528995a49452f9f2404cec74f2efd7d06e0a000a8cd214b02c3666eb"
)

# Cloud Hypervisor kernel source used by the upstream minimal kernel build.
LINUX_COMMIT="46b5aab6f24a7e31a861d66dfe9b559b310a6c2d"

ALIAS="bun-microkernel"

# --- Setup -------------------------------------------------------------------------

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
BTRFS_ROOT="${MJOLNIR_BTRFS_ROOT:-/var/lib/mjolnir/btrfs}"
BASE_DIR="$BTRFS_ROOT/@base"
CACHE_DIR="${BUN_CACHE_DIR:-/var/cache/mjolnir-bun-microkernel}"
PIN_SUFFIX="${BUN_MK_PIN_SUFFIX:-}"
DATE="$(date -u +%Y%m%d)"

die() { echo "build-bun-microkernel: $*" >&2; exit 1; }
log() { echo "=== $*"; }

[[ $EUID -eq 0 ]] || die "must run as root (btrfs subvolumes under $BASE_DIR)"
[[ "$PIN_SUFFIX" =~ ^(-[a-z0-9]+)?$ ]] || die "BUN_MK_PIN_SUFFIX must look like -r2 (got '$PIN_SUFFIX')"
[[ "$BUN_MK_COMMIT" =~ ^[0-9a-f]{40}$ ]] || die "BUN_MK_COMMIT must be a 40-hex commit"
[[ -d "$BASE_DIR" ]] || die "$BASE_DIR does not exist"
for tool in btrfs git musl-gcc python3 sha256sum ldd strip curl flock; do
    command -v "$tool" >/dev/null || die "missing tool: $tool (musl-gcc: apt install musl-tools / pacman -S musl)"
done

BUILD_USER=""
if [[ -n "${SUDO_USER:-}" && "${SUDO_USER}" != "root" ]]; then
    BUILD_USER="$SUDO_USER"
    BUILD_HOME="$(getent passwd "$BUILD_USER" | cut -d: -f6)"
    BUILD_PATH="$BUILD_HOME/.cargo/bin:$BUILD_HOME/.local/bin:/usr/local/bin:/usr/bin:/bin"
else
    BUILD_HOME="$HOME"
    BUILD_PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
fi

# Run a build step as the invoking user (under sudo) or as root.
as_builder() {
    if [[ -n "$BUILD_USER" ]]; then
        sudo -u "$BUILD_USER" -H env PATH="$BUILD_PATH" ${CARGO_TARGET_DIR:+CARGO_TARGET_DIR="$CARGO_TARGET_DIR"} "$@"
    else
        env PATH="$BUILD_PATH" "$@"
    fi
}

exec 9>"$BASE_DIR/.$ALIAS.lock"
flock -n 9 || die "another build-bun-microkernel run holds $BASE_DIR/.$ALIAS.lock"

WORK="$(mktemp -d /tmp/build-bun-microkernel.XXXXXX)"
chmod 755 "$WORK"
[[ -z "$BUILD_USER" ]] || chown "$BUILD_USER" "$WORK"
BUILDING=""
cleanup() {
    if [[ -n "$BUILDING" && -d "$BUILDING" ]]; then
        btrfs subvolume delete "$BUILDING" >/dev/null 2>&1 || rm -rf "$BUILDING"
    fi
    rm -f "$BASE_DIR"/.building-*.guest.json "$BASE_DIR/.$ALIAS.tmp" "$BASE_DIR/.$ALIAS.guest.json.tmp"
    rm -rf "$WORK"
}
trap cleanup EXIT

# --- bun-microkernel source at the pinned commit -----------------------------------

if [[ -z "${BUN_MK_REPO:-}" ]]; then
    if [[ -d "$PROJECT_ROOT/../bun-microkernel/.git" ]]; then
        BUN_MK_REPO="$(cd "$PROJECT_ROOT/../bun-microkernel" && pwd)"
    else
        BUN_MK_REPO="https://github.com/WorldTreeNetwork/bun-microkernel.git"
    fi
fi

log "bun-microkernel $BUN_MK_COMMIT from $BUN_MK_REPO"
if [[ -d "$BUN_MK_REPO/.git" ]]; then
    MK_GIT=(git -c safe.directory='*' -C "$BUN_MK_REPO")
    if ! as_builder "${MK_GIT[@]}" cat-file -e "$BUN_MK_COMMIT^{commit}" 2>/dev/null; then
        as_builder "${MK_GIT[@]}" fetch --quiet origin "$BUN_MK_COMMIT" ||
            die "commit $BUN_MK_COMMIT is not in $BUN_MK_REPO"
    fi
else
    as_builder git init --quiet "$WORK/mk.git"
    MK_GIT=(git -c safe.directory='*' -C "$WORK/mk.git")
    as_builder "${MK_GIT[@]}" fetch --quiet --depth 1 "$BUN_MK_REPO" "$BUN_MK_COMMIT" ||
        die "cannot fetch $BUN_MK_COMMIT from $BUN_MK_REPO (set BUN_MK_REPO to a checkout)"
fi
mkdir -p "$WORK/mk"
[[ -z "$BUILD_USER" ]] || chown "$BUILD_USER" "$WORK/mk"
as_builder "${MK_GIT[@]}" archive "$BUN_MK_COMMIT" guest kernel scripts | as_builder tar -x -C "$WORK/mk"

build_kernel() {
    local src="$WORK/mk/out/kernel/linux"
    [[ ! -f "$WORK/mk/out/kernel/vmlinux-min.features.json" ]] || return 0
    as_builder mkdir -p "$src"
    as_builder git -C "$src" init -q
    as_builder git -C "$src" fetch --quiet --depth 1 "${BUN_MK_LINUX_REPO:-https://github.com/cloud-hypervisor/linux.git}" "$LINUX_COMMIT"
    as_builder git -C "$src" checkout --quiet --detach FETCH_HEAD
    # CH v54 always creates virtio-rng, including when vm.create omits rng.
    cat >>"$WORK/mk/kernel/features.toml" <<'TOML'

[entropy]
note = "Cloud Hypervisor exposes a virtio RNG backed by host entropy."
device = "rng"
kernel = ["HW_RANDOM", "HW_RANDOM_VIRTIO"]
TOML
    as_builder sh "$WORK/mk/scripts/build-kernel.sh"
    # Check the generated blacklist against this build's actual symbol map.
    (cd "$WORK/mk" && as_builder bash -ec 'source scripts/features.sh; source scripts/defaults.sh;
        python3 -I scripts/features.py validate --devices "serial rng pmem net vsock" \
            --vcpus "$MAX_VCPUS" --map out/kernel/vmlinux-min.map \
            "$CMDLINE_PMEM initcall_blacklist=$INITCALL_BLACKLIST_DEFAULT"')
}

log "building /init (musl, static)"
as_builder musl-gcc -static -Os -s -Wall -Wextra -I "$WORK/mk/guest" -o "$WORK/init" "$WORK/mk/guest/init.c"

# --- mjolnir-boot-agent from this repository ---------------------------------------

log "building mjolnir-boot-agent from $PROJECT_ROOT/native"
GIT_SELF=(git -c safe.directory='*' -C "$PROJECT_ROOT")
AGENT_REVISION="$(as_builder "${GIT_SELF[@]}" rev-parse HEAD)"
if [[ -n "$(as_builder "${GIT_SELF[@]}" status --porcelain -- native/mjolnir_guest_agent native/Cargo.lock native/Cargo.toml)" ]]; then
    AGENT_REVISION="$AGENT_REVISION-dirty"
fi
CARGO_ARGS=(--release --locked --target x86_64-unknown-linux-musl
    -p mjolnir-guest-agent --bin mjolnir-boot-agent --no-default-features --features boot)
if (cd "$PROJECT_ROOT/native" && as_builder cargo zigbuild --version >/dev/null 2>&1); then
    (cd "$PROJECT_ROOT/native" && as_builder cargo zigbuild "${CARGO_ARGS[@]}")
else
    (cd "$PROJECT_ROOT/native" && as_builder cargo build "${CARGO_ARGS[@]}")
fi
AGENT_BIN="${CARGO_TARGET_DIR:-$PROJECT_ROOT/native/target}/x86_64-unknown-linux-musl/release/mjolnir-boot-agent"
[[ -x "$AGENT_BIN" ]] || die "boot agent not built: $AGENT_BIN"
strip -o "$WORK/mjolnir-boot-agent" "$AGENT_BIN"

# --- One pin per listed Bun release ------------------------------------------------

mkdir -p "$CACHE_DIR"
chmod 755 "$CACHE_DIR"

# Fetch and verify bun-linux-x64.zip for <version> <sha256>; prints the extracted binary.
fetch_bun() {
    local version="$1" sha="$2"
    local zip="$CACHE_DIR/bun-$version-linux-x64.zip"
    local url="https://github.com/oven-sh/bun/releases/download/bun-v$version/bun-linux-x64.zip"
    if [[ ! -f "$zip" ]] || [[ "$(sha256sum "$zip" | cut -d' ' -f1)" != "$sha" ]]; then
        curl -fsSL --retry 3 -o "$zip.part" "$url" >&2 || die "download failed: $url"
        mv -f "$zip.part" "$zip"
    fi
    local got
    got="$(sha256sum "$zip" | cut -d' ' -f1)"
    [[ "$got" == "$sha" ]] || { rm -f "$zip"; die "bun $version: sha256 $got, expected $sha"; }
    local out="$WORK/bun-$version"
    mkdir -p "$out"
    python3 -I - "$zip" "$out/bun" <<'PY'
import shutil, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z, z.open("bun-linux-x64/bun") as src, open(sys.argv[2], "wb") as dst:
    shutil.copyfileobj(src, dst)
PY
    chmod 755 "$out/bun"
    echo "$out/bun"
}

# Copy the glibc loader (at the binary's PT_INTERP path) and the libraries `ldd`
# resolves, each at the path the host loader found it, which is on that loader's
# default search path (there is no ld.so.cache in the tree).
copy_libs() {
    local bin="$1" tree="$2" line path interp
    interp="$(python3 -I - "$bin" <<'PY'
import struct, sys
with open(sys.argv[1], "rb") as f:
    data = f.read(1 << 20)
assert data[:4] == b"\x7fELF" and data[4] == 2
phoff, = struct.unpack_from("<Q", data, 0x20)
phentsize, phnum = struct.unpack_from("<HH", data, 0x36)
for i in range(phnum):
    off = phoff + i * phentsize
    ptype, = struct.unpack_from("<I", data, off)
    if ptype == 3:
        poff, = struct.unpack_from("<Q", data, off + 8)
        size, = struct.unpack_from("<Q", data, off + 32)
        print(data[poff:poff + size].rstrip(b"\0").decode())
PY
)"
    [[ "$interp" == /* ]] || die "no PT_INTERP in $bin"
    mkdir -p "$tree$(dirname "$interp")"
    cp -L "$interp" "$tree$interp"
    chmod 755 "$tree$interp"

    while IFS= read -r line; do
        [[ "$line" != *"not found"* ]] || die "bun needs a library the host lacks: $line"
        # "libc.so.6 => /usr/lib/libc.so.6 (0x...)"; skip the vdso and the loader line.
        [[ "$line" =~ ^[[:space:]]*([^/[:space:]][^ ]*)\ =\>\ (/[^ ]+)\ \( ]] || continue
        path="${BASH_REMATCH[2]}"
        mkdir -p "$tree$(dirname "$path")"
        cp -L "$path" "$tree$path"
        chmod 755 "$tree$path"
    done < <(ldd "$bin")
}

build_pin() {
    local version="$1" sha="$2" pin="$3"
    local target="$BASE_DIR/$pin"
    BUILDING="$BASE_DIR/.building-$pin"

    log "pin $pin"
    local bun_bin
    bun_bin="$(fetch_bun "$version" "$sha")"
    local reported
    reported="$("$bun_bin" --version)"
    [[ "$reported" == "$version" ]] || die "bun reports $reported, expected $version"

    [[ ! -e "$BUILDING" ]] || btrfs subvolume delete "$BUILDING" >/dev/null 2>&1 || rm -rf "$BUILDING"
    btrfs subvolume create "$BUILDING" >/dev/null
    local t="$BUILDING"
    mkdir -p "$t/bin" "$t/etc" "$t/app" "$t/proc" "$t/sys" "$t/dev" "$t/tmp" "$t/root"
    install -m 0755 "$WORK/init" "$t/init"
    install -m 0755 "$bun_bin" "$t/bin/bun"
    install -m 0755 "$WORK/mjolnir-boot-agent" "$t/bin/mjolnir-boot-agent"
    copy_libs "$bun_bin" "$t"
    printf 'root:x:0:0:root:/root:/bin/false\n' >"$t/etc/passwd"
    printf 'root:x:0:\n' >"$t/etc/group"
    printf '127.0.0.1 localhost\n::1 localhost\n' >"$t/etc/hosts"
    chmod 0644 "$t/etc/passwd" "$t/etc/group" "$t/etc/hosts"
    chmod 1777 "$t/tmp"
    chmod 0700 "$t/root"
    chown -R root:root "$t"

    local f
    for f in /init /bin/bun /bin/mjolnir-boot-agent; do
        [[ -f "$t$f" && -x "$t$f" ]] || die "$pin: $f missing or not executable"
    done

    build_kernel
    local artifacts="$WORK/mk/out/kernel"
    local kernels="$BTRFS_ROOT/@kernels"
    mkdir -p "$kernels"
    # Publish host-only artifacts before guest.json makes the pin discoverable.
    local kernel_dir="$kernels/$pin"
    mkdir -p "$kernel_dir"
    install -m 0444 "$artifacts/vmlinux-min" "$kernel_dir/vmlinux-min"
    python3 -I - "$BASE_DIR/.building-$pin.guest.json" "$artifacts/vmlinux-min.features.json" <<PY
import json, sys
doc = {
    "format": 2,
    "kind": "bun-microkernel",
    "pin": "$pin",
    "bun_version": "$version",
    "bun_sha256": "$sha",
    "bun_microkernel_commit": "$BUN_MK_COMMIT",
    "agent_revision": "$AGENT_REVISION",
    "kernel_manifest": json.load(open(sys.argv[2])),
    "built_at": "$(date -u +%Y-%m-%dT%H:%M:%SZ)",
}
with open(sys.argv[1], "w") as f:
    json.dump(doc, f, indent=2)
    f.write("\n")
PY
    chmod 0444 "$BASE_DIR/.building-$pin.guest.json"

    # The subvolume first, then guest.json: a pin is complete when its guest.json exists.
    btrfs property set -ts "$BUILDING" ro true
    mv -T "$BUILDING" "$target"
    BUILDING=""
    mv -T "$BASE_DIR/.building-$pin.guest.json" "$BASE_DIR/$pin.guest.json"
    sync -f "$BASE_DIR"
    echo "built $target ($(du -sh "$target" | cut -f1))"
}

NEWEST=""
for entry in "${BUN_RELEASES[@]}"; do
    read -r version sha <<<"$entry"
    [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "bad Bun version in BUN_RELEASES: $version"
    [[ "$sha" =~ ^[0-9a-f]{64}$ ]] || die "bad sha256 for Bun $version"
    pin="$ALIAS-$version-$DATE$PIN_SUFFIX"
    if [[ -e "$BASE_DIR/$pin" || -e "$BASE_DIR/$pin.guest.json" ]]; then
        if [[ -d "$BASE_DIR/$pin" && -f "$BASE_DIR/$pin.guest.json" ]]; then
            python3 -I -c 'import json, sys; sys.exit(json.load(open(sys.argv[1])).get("format") != 2)' \
                "$BASE_DIR/$pin.guest.json" || die "$pin has legacy metadata; use BUN_MK_PIN_SUFFIX to build a new pin"
            [[ -f "$BTRFS_ROOT/@kernels/$pin/vmlinux-min" ]] ||
                die "$pin lacks kernel artifacts"
            echo "pin $pin exists; not overwriting it (set BUN_MK_PIN_SUFFIX, or delete the pin by hand)"
        else
            die "$pin is incomplete (subvolume or guest.json missing); remove it by hand"
        fi
    else
        build_pin "$version" "$sha" "$pin"
    fi
    if [[ -z "$NEWEST" ]] || [[ "$(printf '%s\n%s\n' "${NEWEST%% *}" "$version" | sort -V | tail -n1)" == "$version" ]]; then
        NEWEST="$version $pin"
    fi
done

# --- Move the alias ---------------------------------------------------------------

ALIAS_PIN="${NEWEST#* }"
if [[ -e "$BASE_DIR/$ALIAS" && ! -L "$BASE_DIR/$ALIAS" ]]; then
    die "$BASE_DIR/$ALIAS is not a symlink; refusing to replace it"
fi
ln -sfn "$ALIAS_PIN" "$BASE_DIR/.$ALIAS.tmp"
mv -T "$BASE_DIR/.$ALIAS.tmp" "$BASE_DIR/$ALIAS"
ln -sfn "$ALIAS_PIN.guest.json" "$BASE_DIR/.$ALIAS.guest.json.tmp"
mv -T "$BASE_DIR/.$ALIAS.guest.json.tmp" "$BASE_DIR/$ALIAS.guest.json"
sync -f "$BASE_DIR"

log "$ALIAS -> $ALIAS_PIN"
cat "$BASE_DIR/$ALIAS.guest.json"
