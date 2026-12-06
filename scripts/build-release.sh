#!/usr/bin/env bash
# Host build only: never starts a second application/controller.
set -euo pipefail
ROOT="${1:?release source root required}"
STAMP="${2:?release stamp required}"
cd "$ROOT"
export PATH=/root/.local/bin:/root/.cargo/bin:$PATH
export ERL_FLAGS='+S 2:2'
export MIX_ENV=prod
export MIX_HOME="${MJOLNIR_BUILD_CACHE:-/var/cache/mjolnir}/mix"
export HEX_HOME="${MJOLNIR_BUILD_CACHE:-/var/cache/mjolnir}/hex"
mkdir -p "$MIX_HOME" "$HEX_HOME"
mise trust .mise.toml
printf '%s\n' "$STAMP" > priv/release_id
mise exec -- elixir --version
mise exec -- mix local.hex --force --if-missing
mise exec -- mix local.rebar --force --if-missing
mise exec -- mix deps.get --check-locked
# Protected call page (add-call-e2ee §4): before compile/release. Builds only where a verified
# pinned moq workspace is provided; always verifies. A present page that is stale (sources changed),
# unclosed or wrongly pinned refuses the release. An absent page ships no call route unless
# MJOLNIR_REQUIRE_CALL_PAGE=1.
if [ "${MJOLNIR_CALL_PAGE_BUILD:-0}" = 1 ]; then
  bash clients/call-crypto/scripts/build-page.sh priv/call
fi
python3 clients/call-crypto/scripts/check-page.py priv/call --repo .
mise exec -- mix compile --force
mise exec -- mix hex.audit --format sarif --output .release-audit.json
python3 - <<'PY'
import json
with open('.release-audit.json') as f:
    audit = json.load(f)
if not audit.get('runs') or any(run.get('results') for run in audit['runs']):
    raise SystemExit('Release refused: dependency audit findings')
PY
# The staged _build is a copy of the active one. --overwrite keeps old lib/<app>-<vsn>
# directories, and cutover verification checks every directory against the running node.
# A unikernel spawn needs both Zig helpers in priv/ (mjolnir-0wm4); mix release copies priv.
bash scripts/build-reflect-quic.sh
rm -rf _build/prod/rel/mjolnir
mise exec -- mix release mjolnir --overwrite
