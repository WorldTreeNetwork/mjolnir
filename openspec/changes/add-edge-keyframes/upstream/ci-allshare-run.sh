#!/bin/bash
# Reviewable packet for the all-share launcher check. Does not start Docker,
# Nix, or a browser. The commands live in ci-allshare-run-packet.md.
# Refuses unless the parent has released the Framework slot and set RUN_ALLSHARE=1.
set -eu
echo "packet=openspec/changes/add-edge-keyframes/upstream/ci-allshare-run-packet.md" >&2
echo "source=029996b8 accept=4cdde56e" >&2
echo "preserve logs sha256 715642bb… and e326cc80…; do not append them" >&2
if [[ "${RUN_ALLSHARE:-}" != 1 ]]; then
  echo "refusing: C2 holds the heavy slot until the parent releases it" >&2
  exit 2
fi
echo "RUN_ALLSHARE=1 is not this script's launch. Follow the packet. No container is started here." >&2
exit 2
