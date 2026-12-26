#!/usr/bin/env bash
# Build a complete versioned tree, then activate it through /opt/mjolnir.
# --gateway alone updates only the gateway; --full includes the controller.
# --app-only updates the controller/runtime/dependencies without host sidecars.
# MJOLNIR_CALL_ARTIFACT=<dir> with MJOLNIR_CALL_ARTIFACT_SHA256=<provenance digest> puts the
# protected call page in the release. Required once the host has the call origin enabled
# (MJOLNIR_CALL_ORIGIN or MJOLNIR_CALL_TLS_INGRESS_SOCKET set): docs/runbooks/call-page-ingress.md.
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
remote() { ssh -o BatchMode=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=12 "$HOST" "set -e; $1"; }
# Run a command under a wall-clock limit (macOS has no timeout(1)); 124 when it expires.
bounded() {
    local limit="$1"; shift
    python3 -c 'import subprocess, sys
try:
    sys.exit(subprocess.run(sys.argv[2:], timeout=float(sys.argv[1])).returncode)
except subprocess.TimeoutExpired:
    sys.exit(124)' "$limit" "$@"
}
# What a stopped deploy left behind, and what it did not touch (set as the deploy advances).
LIVE_NOTE=""
note_exit() {
    local status=$?
    [[ $status -eq 0 || -z "$LIVE_NOTE" ]] || printf '\nDeploy stopped (exit %s). %s\n' "$status" "$LIVE_NOTE" >&2
    [[ -z "${CALL_WORK:-}" ]] || rm -rf "$CALL_WORK"
}
trap note_exit EXIT
ACTIVE_CODE=/opt/mjolnir
RELEASES=/opt/mjolnir-releases
HOST=""
BUILD_AGENT=false
BUILD_ROOTFS=false
BUILD_GATEWAY=false
BUILD_RUNNER=false
BUILD_RELAY=false
AGENT_IROH=true
FULL_DEPLOY=false
APP_ONLY=false
for arg in "$@"; do
    case "$arg" in
        --agent) BUILD_AGENT=true ;;
        --no-iroh) AGENT_IROH=false ;;
        --rootfs) BUILD_ROOTFS=true ;;
        --gateway) BUILD_GATEWAY=true ;;
        --runner) BUILD_RUNNER=true ;;
        --relay) BUILD_RELAY=true ;;
        --full) FULL_DEPLOY=true ;;
        --app-only) APP_ONLY=true ;;
        -*) echo "Unknown flag: $arg" >&2; exit 1 ;;
        *) HOST="$arg" ;;
    esac
done
HOST="${HOST:-${MJOLNIR_HOST:-}}"
[[ -n "$HOST" ]] || { echo "Usage: $0 user@host [--app-only | --gateway [--full]] [--agent] [--rootfs] [--runner] [--relay]" >&2; exit 1; }
[[ "$HOST" == *@* ]] || HOST="root@$HOST"
if $APP_ONLY && { $BUILD_AGENT || $BUILD_ROOTFS || $BUILD_GATEWAY || $BUILD_RUNNER || $BUILD_RELAY; }; then
    echo '--app-only cannot be combined with sidecar/guest build options' >&2; exit 1
fi
BUILD_ELIXIR=true
if { $BUILD_GATEWAY || $BUILD_RELAY; } && ! $FULL_DEPLOY; then
    BUILD_ELIXIR=false
    if $BUILD_AGENT || $BUILD_ROOTFS || $BUILD_RUNNER; then
        echo 'Use --full when combining --gateway or --relay with other build options' >&2; exit 1
    fi
fi

# Refuse the old layout before rsync can overwrite any running files.
remote "test -L $ACTIVE_CODE && test -d $ACTIVE_CODE" || {
    echo 'Migrate the existing installation to the versioned-release symlink first.' >&2; exit 1;
}
# Protected call page. Decided before anything is staged or built: a release without the page
# does not start on a host that enables the call origin. The host answers one word. Its settings
# never leave it, and "could not tell" is a refusal, never "disabled".
CALL_ARTIFACT=""
CALL_BUILD_ENV=""
CALL_EXPECT=""
CALL_WORK=""
if $BUILD_ELIXIR; then
    CALL_ARTIFACT="${MJOLNIR_CALL_ARTIFACT:-}"
    CALL_SHA256="${MJOLNIR_CALL_ARTIFACT_SHA256:-}"
    PROBE_LIMIT="${MJOLNIR_CALL_PROBE_TIMEOUT:-150}"
    PROBE_STATUS=0
    # Bounded twice: connection setup by ssh, the whole exchange by the wall clock. On a host with
    # calls off this reads one file and asks systemd one question.
    CALL_STATE="$(bounded "$PROBE_LIMIT" ssh -o BatchMode=yes -o ConnectTimeout=20 -o ServerAliveInterval=5 \
        -o ServerAliveCountMax=4 "$HOST" "python3 - call-state /etc/mjolnir/env" < "$SCRIPT_DIR/release_control.py")" || PROBE_STATUS=$?
    refuse_probe() { echo "Refused, nothing changed on $HOST: $1" >&2; exit 1; }
    case "$PROBE_STATUS" in
        0) ;;
        124) refuse_probe "its call origin state did not arrive within ${PROBE_LIMIT}s (slow connection, or a blocked read on the host)." ;;
        255) refuse_probe "ssh could not reach it to ask for its call origin state." ;;
        *) refuse_probe "asking for its call origin state failed on the host (exit $PROBE_STATUS)." ;;
    esac
    case "$CALL_STATE" in
        disabled) ;;
        enabled)
            [[ -n "$CALL_ARTIFACT" ]] || {
                echo "Refused, nothing changed: $HOST has the call origin enabled, so this release needs the call page." >&2
                echo 'Set MJOLNIR_CALL_ARTIFACT and MJOLNIR_CALL_ARTIFACT_SHA256 (docs/runbooks/call-page-ingress.md).' >&2
                exit 1
            } ;;
        refused)
            # The host said why on stderr, above.
            refuse_probe "its call origin state is not safe to deploy onto. Fix it with scripts/call-origin.sh on the host (docs/runbooks/call-page-ingress.md)." ;;
        *) refuse_probe "its call origin state came back as ${#CALL_STATE} unexpected bytes (a login banner on stdout?). Expected one word." ;;
    esac
    if [[ -n "$CALL_ARTIFACT" ]]; then
        [[ "$CALL_SHA256" =~ ^[0-9a-f]{64}$ ]] || {
            echo 'MJOLNIR_CALL_ARTIFACT needs MJOLNIR_CALL_ARTIFACT_SHA256: 64 lowercase hex, kept apart from the artifact' >&2
            exit 1
        }
        # A private copy of the three inputs. The copy is what is verified and the copy is what is
        # sent, so nothing read here can differ from what was checked.
        CALL_WORK="$(mktemp -d)"
        mkdir "$CALL_WORK/in"
        export PYTHONDONTWRITEBYTECODE=1
        for file in provenance.json SHA256SUMS; do
            [[ -f "$CALL_ARTIFACT/$file" ]] || { echo "MJOLNIR_CALL_ARTIFACT has no $file" >&2; exit 1; }
            cp "$CALL_ARTIFACT/$file" "$CALL_WORK/in/$file"
        done
        # Only to find the third file. The name is not trusted until stage has verified it.
        CALL_TAR="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["archive"]["name"])' "$CALL_WORK/in/provenance.json" 2>/dev/null)" || CALL_TAR=""
        [[ "$CALL_TAR" =~ ^call-page-[0-9a-f]{16,64}\.tar$ ]] || { echo 'MJOLNIR_CALL_ARTIFACT: provenance.json names no call-page-<hex>.tar archive' >&2; exit 1; }
        [[ -f "$CALL_ARTIFACT/$CALL_TAR" ]] || { echo "MJOLNIR_CALL_ARTIFACT has no $CALL_TAR" >&2; exit 1; }
        cp "$CALL_ARTIFACT/$CALL_TAR" "$CALL_WORK/in/$CALL_TAR"
        # The same ingestion build-release.sh repeats on the host, against the tree being sent.
        python3 "$PROJECT_ROOT/clients/call-crypto/scripts/artifact.py" stage "$CALL_WORK/in" "$CALL_WORK/call" \
            --expect-provenance-sha256 "$CALL_SHA256" --repo "$PROJECT_ROOT" --record "$CALL_WORK/record.json"
        python3 "$PROJECT_ROOT/clients/call-crypto/scripts/check-page.py" "$CALL_WORK/call" --repo "$PROJECT_ROOT" --require
        # From the verified record, and constrained again here: these reach a remote root shell.
        CALL_TAR="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["archive_name"])' "$CALL_WORK/record.json")"
        CALL_BUILD="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["build_id"])' "$CALL_WORK/record.json")"
        [[ "$CALL_TAR" =~ ^call-page-[0-9a-f]{16,64}\.tar$ && "$CALL_BUILD" =~ ^[0-9a-f]{16,64}$ ]] || {
            echo 'Refused: the verified artifact record holds an unsafe archive name or build id' >&2; exit 1; }
        CALL_EXPECT=" --expect-call-build $CALL_BUILD --expect-call-provenance $CALL_SHA256"
    fi
fi
REVISION="$(git -C "$PROJECT_ROOT" rev-parse --short=12 HEAD)"
RELEASE_NAME="$REVISION-$(date -u +%Y%m%dT%H%M%SZ)-$$"
REMOTE_CODE="$RELEASES/$RELEASE_NAME"
# Send the current staging helper, not a possibly old installed version.
remote "python3 - stage '$RELEASE_NAME'" < "$SCRIPT_DIR/release_control.py"
# Each destination is new. Never rsync through the active symlink. Receiver
# caches/helpers seeded by stage are protected; removed source files disappear.
rsync -az --delete --filter=':- .gitignore' --exclude='.git' --exclude='.env' \
    --exclude='.beads' --exclude='.beads.gate.lock' \
    --filter='P /bin/***' --filter='P /_build/***' --filter='P /deps/***' \
    --filter='P /native/**/target/***' --filter='P /native/target/***' \
    "$PROJECT_ROOT/" "$HOST:$REMOTE_CODE/"
remote "printf '%s\\n' '$REVISION' > '$REMOTE_CODE/.source-revision'"
LIVE_NOTE="Live state is unchanged: the running controller, its unit, the active link and the gateway were not touched. Left on $HOST: the staged tree $REMOTE_CODE (safe to delete)."
if [[ -n "$CALL_ARTIFACT" ]]; then
    # After rsync --delete. Written by the remote user, so ownership and modes are the host's.
    remote "umask 077; mkdir '$REMOTE_CODE/.call-artifact'"
    for file in SHA256SUMS provenance.json "$CALL_TAR"; do
        remote "umask 077; cat > '$REMOTE_CODE/.call-artifact/$file'" < "$CALL_WORK/in/$file"
    done
    # Verify on the host NOW, with the checks build-release.sh will repeat: a transfer or host-side
    # refusal has to come before any step that cannot be undone (--rootfs replaces a base image).
    remote "umask 077; cd '$REMOTE_CODE'; mkdir .call-verify; python3 clients/call-crypto/scripts/artifact.py stage .call-artifact .call-verify/call --expect-provenance-sha256 $CALL_SHA256 --repo .; python3 clients/call-crypto/scripts/check-page.py .call-verify/call --repo . --require; rm -rf .call-verify"
    CALL_BUILD_ENV="--setenv=MJOLNIR_CALL_ARTIFACT='$REMOTE_CODE/.call-artifact' --setenv=MJOLNIR_CALL_ARTIFACT_SHA256=$CALL_SHA256 --setenv=MJOLNIR_REQUIRE_CALL_PAGE=1 "
fi
# Trust the staged tool pins explicitly; use mise exec in noninteractive shells.
# shellcheck disable=SC2016 # Expanded by the remote shell.
MISE_ACTIVATE='export PATH=/root/.local/bin:/root/.cargo/bin:$PATH; command -v mise >/dev/null'
remote "$MISE_ACTIVATE; cd '$REMOTE_CODE'; mise trust .mise.toml"
native_build() {
    local kind="$1" flags="${2:-}"
    remote "systemd-run --quiet --wait --pipe --collect --property=User=root --property=SetLoginEnvironment=yes --property=CPUQuota=200% --property=MemoryMax=4G --unit='mjolnir-native-$kind-$RELEASE_NAME' /bin/bash '$REMOTE_CODE/scripts/build-native.sh' '$REMOTE_CODE' '$kind' $flags"
}
if $BUILD_AGENT; then
    AGENT_FLAGS=""
    $AGENT_IROH || AGENT_FLAGS=--no-iroh
    native_build agent "$AGENT_FLAGS"
fi
if $BUILD_ROOTFS; then
    DISTRO="${ROOTFS_DISTRO:-arch}"
    [[ "$DISTRO" =~ ^[a-zA-Z0-9._-]+$ ]] || { echo 'Invalid ROOTFS_DISTRO' >&2; exit 1; }
    LIVE_NOTE="The base image @base/$DISTRO on $HOST may have been REPLACED (--rootfs); that is not undone. The running controller, its unit, the active link and the gateway were not touched. Also left: the staged tree $REMOTE_CODE."
    remote "$MISE_ACTIVATE; cd '$REMOTE_CODE'; AGENT_BIN=native/target/x86_64-unknown-linux-musl/release/mjolnir-agent bash scripts/build-rootfs-$DISTRO.sh /var/lib/mjolnir/btrfs/@base/$DISTRO"
fi
if $BUILD_GATEWAY; then
    native_build gateway
    # Ask the binary just built whether it accepts the configuration on disk (base plus
    # drop-ins) before anything else changes: with --full the controller is activated next.
    remote "python3 '$REMOTE_CODE/scripts/release_control.py' gateway check --binary '$REMOTE_CODE/native/target/release/mjolnir-gateway'"
fi
if $BUILD_ELIXIR; then
    remote "systemd-run --quiet --wait --pipe --collect --property=User=root --property=SetLoginEnvironment=yes --property=CPUQuota=200% --property=MemoryMax=4G --unit='mjolnir-build-$RELEASE_NAME' ${CALL_BUILD_ENV}/bin/bash '$REMOTE_CODE/scripts/build-release.sh' '$REMOTE_CODE' '$RELEASE_NAME'"
    if ! $APP_ONLY; then
        # Finish native compilation before changing the running controller.
        native_build blob
        native_build aie
    fi
    # Remote systemd owns activation so an SSH disconnect cannot abandon rollback.
    LIVE_NOTE="Activation did not complete. If it had begun, it rolled the controller back; read the journal on $HOST (/var/lib/mjolnir/releases/<newest>/activation.json): no journal means it was refused before cutover and nothing live changed. Left: the staged tree $REMOTE_CODE."
    remote "systemd-run --quiet --wait --pipe --collect --unit='mjolnir-release-$RELEASE_NAME' /bin/bash '$REMOTE_CODE/scripts/cutover-release.sh' '$REMOTE_CODE'$CALL_EXPECT"
    LIVE_NOTE="The controller on $HOST is now the new release $REMOTE_CODE; a later step failed."
    if ! $APP_ONLY; then
        remote "bash $ACTIVE_CODE/scripts/ensure-host-modules.sh; bash $ACTIVE_CODE/scripts/ensure-host-nat.sh --install-unit; bash $ACTIVE_CODE/scripts/ensure-host-api-addr.sh --install-unit"
        remote "cd $ACTIVE_CODE; bash scripts/install-blob-door.sh --install-only; bash scripts/install-redis.sh; bash scripts/install-aie-sidecar.sh --install-only"
        remote "cp $ACTIVE_CODE/systemd/mjolnir-cert-renew.service $ACTIVE_CODE/systemd/mjolnir-cert-renew.timer /etc/systemd/system/; systemctl daemon-reload; systemctl enable --now mjolnir-cert-renew.timer"
    fi
fi
if $BUILD_GATEWAY; then
    # A gateway that rejects the configuration on disk exits at start and takes every site with
    # it. So the NEW binary validates the complete merged configuration first and nothing is
    # installed if it refuses; a restart that does not stay up puts the previous binary and unit
    # back (release_control.py gateway_deploy).
    remote "python3 '$REMOTE_CODE/scripts/release_control.py' gateway deploy '$REMOTE_CODE/native/target/release/mjolnir-gateway' '$REMOTE_CODE/systemd/mjolnir-gateway.service'"
fi
if $BUILD_RELAY; then
    # Only this flag installs, starts, stops, or removes the relay and its rule.
    native_build relay
    remote "bash '$REMOTE_CODE/scripts/relay-deploy-remote.sh'"
fi
if $BUILD_RUNNER; then
    remote 'set -e; if test ! -d /opt/forgejo-runner-build/.git; then git clone -b mjolnir http://10.255.255.1:3000/identikey/forgejo-runner.git /opt/forgejo-runner-build; else git -C /opt/forgejo-runner-build fetch origin; git -C /opt/forgejo-runner-build checkout mjolnir; git -C /opt/forgejo-runner-build reset --hard origin/mjolnir; fi; cd /opt/forgejo-runner-build; go build -o /usr/local/bin/forgejo-runner-mjolnir .; systemctl restart forgejo-runner; systemctl is-active --quiet forgejo-runner'
fi
LIVE_NOTE=""
echo "Deploy complete. Active controller: $ACTIVE_CODE; staged tree: $REMOTE_CODE"
