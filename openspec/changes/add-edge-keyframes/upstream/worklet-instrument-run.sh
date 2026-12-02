#!/bin/sh
# One bounded worklet repro. Does not start Nix or a container.
# Requires bun 1.4.4, the version of the matched base/port failures.
# Applies upstream/0004-instrument-worklet-listen.patch in a temporary copy
# of js/common only. Does not set server.host.
# Usage: worklet-instrument-run.sh /path/to/moq-checkout
set -eu
root=${1:?checkout}
here=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
bun_version=$(bun --version)
case $bun_version in
  1.4.4) ;;
  *)
    echo "refusing: bun is $bun_version, matched runs used 1.4.4" >&2
    exit 2
    ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/js/common"
cp -a "$root/js/common/." "$work/js/common/"
# The patch paths are repo-relative. Apply from a tiny tree.
mkdir -p "$work/tree/js/common"
cp -a "$root/js/common/." "$work/tree/js/common/"
patch -p1 -d "$work/tree" < "$here/0004-instrument-worklet-listen.patch"
if [ -d "$root/node_modules" ]; then
  ln -s "$root/node_modules" "$work/tree/node_modules"
fi
cd "$work/tree"
bun --no-env-file test js/common/worklet.test.ts
