#!/bin/bash
set -euo pipefail

usage() {
    cat <<'USAGE'
Usage: install-blob-tools.sh ROLE DEST --mjolnir-dir DIR [--ikey-dir DIR]

Copy prebuilt executables from trusted build output directories. DEST must
be a new directory under an existing parent. Its ancestors must be real
directories owned by root or the invoking user, with no group or other
write permission. On macOS, ancestors with ACL allow entries are refused.

Roles:
  owner   ikey, mjolnir-blob-authority
  client  mjolnir, mj -> mjolnir, ikey, mjolnir-blob, mjolnir-blob-publish
  ci      mjolnir, mj -> mjolnir, mjolnir-blob-publish
  host    mjolnir, mj -> mjolnir, mjolnir-blob-managed

--ikey-dir is required for owner and client. Relative paths are accepted.
Use the installed mjolnir or mj directly so helpers resolve beside mjolnir.
USAGE
}

die() {
    printf 'install-blob-tools: %s\n' "$*" >&2
    exit 1
}

if [[ "${1:-}" == --help && $# == 1 ]]; then
    usage
    exit 0
fi
if [[ $# -lt 2 ]]; then
    usage >&2
    exit 2
fi

role="$1"
dest="$2"
shift 2
case "$role" in
    owner) binaries=(ikey mjolnir-blob-authority) ;;
    client) binaries=(mjolnir ikey mjolnir-blob mjolnir-blob-publish) ;;
    ci) binaries=(mjolnir mjolnir-blob-publish) ;;
    host) binaries=(mjolnir mjolnir-blob-managed) ;;
    *) die "unknown role: $role (see --help)" ;;
esac

mjolnir_dir=
ikey_dir=
while [[ $# -gt 0 ]]; do
    [[ $# -ge 2 && -n "$2" ]] || die "expected a directory for $1"
    case "$1" in
        --mjolnir-dir)
            [[ -z "$mjolnir_dir" ]] || die "duplicate $1"
            mjolnir_dir="$2"
            ;;
        --ikey-dir)
            [[ -z "$ikey_dir" ]] || die "duplicate $1"
            ikey_dir="$2"
            ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
    shift 2
done
[[ -n "$mjolnir_dir" && -d "$mjolnir_dir" ]] || die "supply an existing --mjolnir-dir"
if [[ "$role" == owner || "$role" == client ]]; then
    [[ -n "$ikey_dir" && -d "$ikey_dir" ]] || die "supply an existing --ikey-dir"
fi

platform="$(uname -s)"
case "$platform" in
    Darwin|Linux) ;;
    *) die "unsupported platform: $platform" ;;
esac

check_parent() {
    local path="$1" metadata owner mode acl
    [[ ! -L "$path" && -d "$path" ]] || die "ancestor must be a real directory: $path"
    if [[ "$platform" == Darwin ]]; then
        metadata="$(stat -f '%u %Lp' "$path")"
        acl="$(LC_ALL=C ls -qlde "$path")"
        if [[ "${acl#*$'\n'}" != "$acl" && "${acl#*$'\n'}" == *" allow "* ]]; then
            die "ancestor has an ACL allow entry: $path"
        fi
    else
        metadata="$(stat -c '%u %a' "$path")"
    fi
    read -r owner mode <<< "$metadata"
    [[ "$owner" == 0 || "$owner" == "$EUID" ]] || die "untrusted ancestor owner: $path"
    (( (8#$mode & 0022) == 0 )) || die "group or other writable ancestor: $path"
}

[[ -n "$dest" && "$dest" != */ ]] || die "supply a destination with a directory name"
[[ "$dest" == /* ]] || dest="$(pwd -P)/$dest"

# Inspect each ancestor before descending through it. A writable ancestor
# could otherwise let another user swap a checked path before installation.
remaining="${dest#/}"
parent=/
check_parent "$parent"
while [[ "$remaining" == */* ]]; do
    component="${remaining%%/*}"
    remaining="${remaining#*/}"
    case "$component" in
        ''|.) continue ;;
        ..) die "destination may not contain '..'" ;;
    esac
    parent="${parent%/}/$component"
    check_parent "$parent"
done
case "$remaining" in
    ''|.|..) die "invalid destination directory name" ;;
esac
dest="${parent%/}/$remaining"

sources=()
for binary in "${binaries[@]}"; do
    source_dir="$mjolnir_dir"
    [[ "$binary" != ikey ]] || source_dir="$ikey_dir"
    source_path="$source_dir/$binary"
    [[ "$source_path" == /* ]] || source_path="./$source_path"
    [[ ! -L "$source_path" && -f "$source_path" && -s "$source_path" && -x "$source_path" ]] ||
        die "expected a nonempty regular executable: $source_path"
    sources+=("$source_path")
done

# mkdir reserves the destination without replacing anything, even if another
# installer chose the same path. Keep the directory private during copying.
umask 077
mkdir "$dest" || die "could not create fresh destination: $dest"
trap 'rm -rf "$dest"' EXIT
trap 'exit 1' HUP INT TERM

for index in "${!binaries[@]}"; do
    installed="$dest/${binaries[index]}"
    install -m 0755 "${sources[index]}" "$installed"
    if [[ "$platform" == Darwin ]]; then
        # Re-sign the installed copy as in build-client.sh.
        codesign --force --sign - "$installed"
    fi
done
if [[ "$role" != owner ]]; then
    ln -s mjolnir "$dest/mj"
fi
chmod 0755 "$dest"
trap - EXIT HUP INT TERM
printf 'Installed %s blob tools in %s\n' "$role" "$dest"
