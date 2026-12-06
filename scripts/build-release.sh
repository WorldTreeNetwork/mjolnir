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
# Protected call page (add-call-e2ee §4, C3 server review R2/R3): before compile/release.
# MJOLNIR_CALL_ARTIFACT names an artifact directory made by
# clients/call-crypto/scripts/produce-artifact.sh (explicit handoff; no JS tooling on this host).
# It is verified and staged into a NEW priv/call (artifact.py stage), checked against THIS source
# tree (check-page --require: closed set, canonical build id, current sources), and then
# bound into the compiled release by Mjolnir.CallPage.Embedded. Without an artifact, any leftover
# priv/call is removed so the release embeds no page; the controller then refuses to start with
# MJOLNIR_CALL_ORIGIN or MJOLNIR_CALL_TLS_INGRESS_SOCKET set (CallPage.require_page!/0).
rm -rf priv/call
if [ -n "${MJOLNIR_CALL_ARTIFACT:-}" ]; then
  python3 clients/call-crypto/scripts/artifact.py stage "$MJOLNIR_CALL_ARTIFACT" priv/call
  python3 clients/call-crypto/scripts/check-page.py priv/call --repo . --require
else
  echo "build-release: no MJOLNIR_CALL_ARTIFACT; this release embeds no call page"
fi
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
