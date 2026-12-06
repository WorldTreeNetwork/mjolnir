# Parent fresh-staging format verification, 2026-12-06 UTC

The repeated NIXFMT_CHECK 1 is from stale staging, not the current 0005 artifact.
No source repair was needed. On Framework, parent reconstructed flake.nix from
exact base 7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5 in a private scratch directory,
applied current 0003 and 0005 with GNU patch --batch --fuzz=0, and ran the pinned
/nix/store/fmkxsrlqfa84c3dqc872g19nf24b8yly-nixfmt-1.5.0/bin/nixfmt in a disposable
network-none container (one CPU, 512 MiB, read-only Nix store, 30-second bound).
The formatter made no change. A separate --check of flake.nix and both added Nix
helpers exited 0. The formatter containers exited and were removed; no CI or
other running container was touched.

Fresh before/after formatter flake.nix SHA-256:
780886d87d9a307e4d12624c2bccd0b5161bb456e4df99f18cba55adf18b154f

The existing /tmp/moq-nix-store/allshare-full-r2-src/flake.nix still hashes to:
843caf1cd0ace50053f49aa0ee066f6690fce578866562beba9eeab1bd38e2c0

Its sole difference from the fresh file is the old one-line nixpkgsHandles
import attribute set; current 0005 expands that set to the formatter's four-line
form. That old source was not changed. New full CI must stage current patches
from the clean base, verify consumed-file hashes, and record a new tree identity;
reusing the r2 source directory without applying the repaired artifact would
reintroduce this formatting failure.

This establishes formatting only. b9decc8e's nextest ci Rust pass used rebuilt
binaries and a different test inventory from the failed full run. It remains
non-reproduction, not a full-CI pass or an explanation of that historical failure.
