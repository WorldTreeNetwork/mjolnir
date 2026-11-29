#!/bin/bash
# First command of `nix develop --command`. Not a login shell.
set -eu
echo "PREFLIGHT_GIT $(command -v git) $(git --version)"
echo "PREFLIGHT_TREE $(git rev-parse HEAD) $(git rev-parse 'HEAD^{tree}')"
echo "PREFLIGHT_RUSTC $(rustc --version)"
echo "PREFLIGHT_BUN $(bun --version)"
test -x "$(command -v git)"
exec just ci --all
