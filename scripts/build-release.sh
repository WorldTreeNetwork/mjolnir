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
# After `mix release`, release_control.py seal-call-page checks that the packaged page is that same
# verified page, file for file, and writes the release's .call-page.json. Activation compares the
# compiled-in page with that record (call delivery review 2026-12-26, findings 4 and 6).
# Without an artifact: off is allowed (any leftover priv/call is removed, so the release embeds no
# page), but a call-enabled build is refused HERE, before compile: MJOLNIR_CALL_ORIGIN,
# MJOLNIR_CALL_TLS_INGRESS_SOCKET or MJOLNIR_REQUIRE_CALL_PAGE set. The controller still refuses
# to start enabled without a page (CallPage.require_page!/0) for enablement after packaging.
rm -rf priv/call
rm -f .call-page.json .call-page.stage.json
CALL_DIGEST=
if [ -n "${MJOLNIR_CALL_ARTIFACT:-}" ]; then
  [ -n "${MJOLNIR_CALL_ARTIFACT_SHA256:-}" ] || {
    echo "build-release: MJOLNIR_CALL_ARTIFACT needs MJOLNIR_CALL_ARTIFACT_SHA256 (the provenance.json sha256 the producer printed)" >&2
    exit 1
  }
  # rsync -a keeps the sender's uid and modes on everything it sent. The page is compiled and
  # packaged from this tree, so the builder takes ALL of it, drops group/other write, and needs
  # the directory that holds the tree to be its own too: nobody else can swap a file between the
  # checks below (artifact.py stage checks priv itself). -h: links are retargeted, never followed.
  [ -d priv ] && [ ! -L priv ] || { echo "build-release: priv must be a real directory" >&2; exit 1; }
  chown -hR "$(id -u):$(id -g)" . && chmod -R go-w .
  python3 -c 'import os, stat, sys
for path in (".", ".."):
    s = os.lstat(path)
    if not stat.S_ISDIR(s.st_mode) or s.st_uid != os.geteuid() or s.st_mode & 0o022:
        sys.exit("build-release: %s must be a real directory owned by the builder, not group/other writable" % os.path.abspath(path))'
  python3 clients/call-crypto/scripts/artifact.py stage "$MJOLNIR_CALL_ARTIFACT" priv/call \
    --expect-provenance-sha256 "$MJOLNIR_CALL_ARTIFACT_SHA256" --repo . --record .call-page.stage.json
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
if [ -n "$CALL_DIGEST" ]; then
  # Packaging is outside the compile check above, so look once more, then at what was packaged.
  [ "$(python3 clients/call-crypto/scripts/artifact.py digest priv/call)" = "$CALL_DIGEST" ] || {
    echo "build-release: priv/call changed during packaging; refusing the release" >&2
    exit 1
  }
  python3 scripts/release_control.py seal-call-page . .call-page.stage.json
  rm -f .call-page.stage.json
fi
