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
# Protected call page (add-call-e2ee §4, C3 server reviews R2/R3 and 47dd4bcc F1/F2): before
# compile/release. MJOLNIR_CALL_ARTIFACT names an artifact directory made by
# clients/call-crypto/scripts/produce-artifact.sh (explicit handoff; no JS tooling on this host)
# and MJOLNIR_CALL_ARTIFACT_SHA256 the sha256 of its provenance.json, which the producer prints
# and the caller passes SEPARATELY from the directory. artifact.py stage checks that digest, the
# provenance pins (moq, lock, bun, node, pinned dependency tree; never recorded-unpinned) and this
# tree's sources, then extracts into a NEW private priv/call (0700/0600); check-page --require
# checks the closed set, canonical build id and current sources. The staged tree's digest is taken
# before and after `mix compile`, which binds it into Mjolnir.CallPage.Embedded, and must be equal.
# Without an artifact: off is allowed (any leftover priv/call is removed, so the release embeds no
# page), but a call-enabled build is refused HERE, before compile: MJOLNIR_CALL_ORIGIN,
# MJOLNIR_CALL_TLS_INGRESS_SOCKET or MJOLNIR_REQUIRE_CALL_PAGE set. The controller still refuses
# to start enabled without a page (CallPage.require_page!/0) for enablement after packaging.
rm -rf priv/call
CALL_DIGEST=
if [ -n "${MJOLNIR_CALL_ARTIFACT:-}" ]; then
  [ -n "${MJOLNIR_CALL_ARTIFACT_SHA256:-}" ] || {
    echo "build-release: MJOLNIR_CALL_ARTIFACT needs MJOLNIR_CALL_ARTIFACT_SHA256 (the provenance.json sha256 the producer printed)" >&2
    exit 1
  }
  # rsync -a keeps the sender's uid on priv/; the builder takes it and drops group/other write so
  # the staged tree's parent is the builder's alone (artifact.py stage checks both).
  [ -d priv ] && [ ! -L priv ] || { echo "build-release: priv must be a real directory" >&2; exit 1; }
  chown "$(id -u):$(id -g)" priv && chmod go-w priv
  python3 clients/call-crypto/scripts/artifact.py stage "$MJOLNIR_CALL_ARTIFACT" priv/call \
    --expect-provenance-sha256 "$MJOLNIR_CALL_ARTIFACT_SHA256" --repo .
  python3 clients/call-crypto/scripts/check-page.py priv/call --repo . --require
  CALL_DIGEST=$(python3 clients/call-crypto/scripts/artifact.py digest priv/call)
else
  for v in MJOLNIR_CALL_ORIGIN MJOLNIR_CALL_TLS_INGRESS_SOCKET MJOLNIR_REQUIRE_CALL_PAGE; do
    case "$v=${!v:-}" in
      MJOLNIR_REQUIRE_CALL_PAGE= | MJOLNIR_REQUIRE_CALL_PAGE=0 | *=) ;;
      *)
        echo "build-release: $v is set (call surface enabled/required) but MJOLNIR_CALL_ARTIFACT is not; refusing before compile" >&2
        exit 1 ;;
    esac
  done
  echo "build-release: no MJOLNIR_CALL_ARTIFACT; this release embeds no call page"
fi
mise exec -- mix compile --force
if [ -n "$CALL_DIGEST" ]; then
  [ "$(python3 clients/call-crypto/scripts/artifact.py digest priv/call)" = "$CALL_DIGEST" ] || {
    echo "build-release: priv/call changed during compile; refusing the release" >&2
    exit 1
  }
fi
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
