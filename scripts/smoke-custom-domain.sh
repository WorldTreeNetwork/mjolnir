#!/usr/bin/env bash
# Smoke test + rollback for custom-domain serving (Deploy.Registry -> gateway routes).
#
# Prerequisites:
#   - ssh access to the mjolnir host (MJOLNIR_HOST, or pass as $2)
#   - jq, curl, openssl installed locally
#
# What it does:
#   verify   Discovers every app with a custom_domain from GET /api/apps, then asserts
#            for each: a [[route]] exists in the gateway drop-in (apex + subdomain,
#            not one hostname string), the origin serves the expected path and
#            status with a cert whose SAN covers the domain, and the public URL
#            does the same. Also asserts the ACME cache still matches the recorded
#            baseline.
#            Optional: --path PATH --status CODE (default / and 200) and
#            --expect APP=PATH:CODE, repeated per app. --host overrides MJOLNIR_HOST.
#            A bare extra argument is still the SSH target.
#   snapshot Records the current route drop-in + ACME cert fingerprint as the rollback
#            baseline. Run this when things are known-good, e.g. before a deploy.
#   restore-apex <apex>
#            Re-adds an apex to :gateway_apexes and regenerates routes. This is the fix
#            when an orchestrator restart drops a custom-domain apex.
#   restore-routes
#            Restores the snapshotted route drop-in and reloads the gateway directly,
#            bypassing the orchestrator. Stopgap for when the reconciler itself is broken;
#            a later VM lifecycle event will regenerate the file, so follow with
#            restore-apex.
#
# Background — why each assertion is written the way it is:
#   * The apex list is the ONLY restart-volatile piece. Deploy.Registry is durable (one
#     JSON per app under /var/lib/mjolnir/deploy/registry/), so custom_domain survives a
#     restart; :gateway_apexes lives in config + MJOLNIR_GATEWAY_APEXES and a runtime
#     put_env does NOT survive. If a domain 404s after a restart, suspect the apex first.
#   * Origin curl MUST use -k: a Cloudflare Origin CA cert is trusted only by Cloudflare,
#     never by a public root store. A cert error at the origin is expected, not an outage.
#     So we assert on the SAN instead. Assert on the SAN, NOT the issuer string: issuer OU
#     is "CloudFlare Origin SSL Certificate Authority" while SUBJECT OU is "CloudFlare
#     Origin CA" -- grepping the wrong field yields a false "wrong cert".
#   * The ACME fingerprint is a rate-limit tripwire. [acme].domains in gateway.toml is a
#     PINNED worldtree SAN list, independent of :gateway_apexes, so adding a custom-domain
#     apex must never widen it. If the fingerprint changes after a deploy that did not
#     intend to renew, the gateway re-issued and burned Let's Encrypt quota.
#
# Run: scripts/smoke-custom-domain.sh verify [--host root@45.76.77.97] [--path /] [--status 200] [--expect app=/health:200]
# Exit codes: 0 success, non-zero on any failed assertion.

set -uo pipefail

CMD="${1:-verify}"

# A route block stores subdomain and apex separately. The hostname is those
# fields joined, or the apex alone when subdomain is empty.
route_matches() {
  local domain="$1"
  python3 -c '
import sys
domain = sys.argv[1]

def grab(block, key):
    prefix = key + " "
    for line in block.splitlines():
        stripped = line.strip()
        if stripped.startswith(key) and "=" in stripped:
            val = stripped.split("=", 1)[1].strip()
            if len(val) >= 2 and val[0] == "\"" and val[-1] == "\"":
                val = val[1:-1]
            return val
    return None

text = sys.stdin.read()
for block in text.split("[[route]]")[1:]:
    apex = grab(block, "apex")
    sub = grab(block, "subdomain")
    if not apex:
        continue
    host = apex if not sub else sub + "." + apex
    if host == domain:
        sys.exit(0)
sys.exit(1)
' "$domain"
}

# curl --resolve needs an address. An SSH config alias is not one.
connect_ip_for_ssh_target() {
  local target="$1" host configured ip
  host="${target#*@}"
  if [[ "$host" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    printf '%s\n' "$host"
    return 0
  fi
  configured="$(ssh -G "$host" 2>/dev/null | awk '/^hostname /{print $2; exit}')"
  if [[ -n "$configured" ]]; then
    host="$configured"
  fi
  if [[ "$host" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    printf '%s\n' "$host"
    return 0
  fi
  ip="$(python3 -c 'import socket,sys; print(socket.getaddrinfo(sys.argv[1], 443, socket.AF_INET)[0][4][0])' "$host")" || return 1
  printf '%s\n' "$ip"
}

# Prints the path and the expected status, one per line.
expectation_for() {
  local app="$1" spec name rest path status
  path="$EXPECT_PATH"
  status="$EXPECT_STATUS"
  if [[ -n "${EXPECT_FILE:-}" && -f "$EXPECT_FILE" ]]; then
    while IFS= read -r spec; do
      name="${spec%%=*}"
      rest="${spec#*=}"
      if [[ "$name" == "$app" && "$rest" == *:* ]]; then
        path="${rest%:*}"
        status="${rest##*:}"
      fi
    done < "$EXPECT_FILE"
  fi
  printf '%s\n%s\n' "$path" "$status"
}

# Tests source this file with SMOKE_CUSTOM_DOMAIN_LIB=1 and stop before SSH.
if [[ "${SMOKE_CUSTOM_DOMAIN_LIB:-}" == "1" ]]; then
  return 0
fi

HOST="${MJOLNIR_HOST:-root@45.76.77.97}"
EXPECT_PATH="/"
EXPECT_STATUS="200"
EXPECT_FILE=""
APEX_ARG=""
if [[ $# -gt 0 ]]; then
  shift
fi
while [[ $# -gt 0 ]]; do
  case "$1" in
    --host) HOST="${2:-}"; shift 2 ;;
    --path) EXPECT_PATH="${2:-}"; shift 2 ;;
    --status) EXPECT_STATUS="${2:-}"; shift 2 ;;
    --expect)
      if [[ -z "$EXPECT_FILE" ]]; then
        EXPECT_FILE="$(mktemp -t mjolnir-smoke-expect.XXXXXX)"
      fi
      printf '%s\n' "${2:-}" >> "$EXPECT_FILE"
      shift 2
      ;;
    --) shift; break ;;
    -*) echo "unknown argument: $1" >&2; exit 2 ;;
    *)
      if [[ "$CMD" == "restore-apex" && -z "$APEX_ARG" ]]; then
        APEX_ARG="$1"
      else
        HOST="$1"
      fi
      shift
      ;;
  esac
done

MJ=/opt/mjolnir/_build/prod/rel/mjolnir/bin/mjolnir
ROUTES=/etc/mjolnir/gateway.d/apps.toml
ACME=/var/lib/mjolnir-gateway/acme/fullchain.pem
STATE=/var/lib/mjolnir/deploy/smoke-baseline

fail=0
ok()   { printf '  \033[32mok\033[0m    %s\n' "$*"; }
bad()  { printf '  \033[31mFAIL\033[0m  %s\n' "$*"; fail=1; }
note() { printf '  --    %s\n' "$*"; }

# `mjolnir rpc` needs RELEASE_NODE/RELEASE_COOKIE or it dies :noconnection, and there is
# no `mjolnir` on the host PATH -- hence sourcing the env and the absolute path.
rpc() { ssh "$HOST" "set -a; . /etc/mjolnir/env; set +a; $MJ rpc '$1'"; }

# Operator curl. The socket is the principal once the release has created
# it. Until then, TCP loopback still authenticates on the running BEAM.
api() { ssh "$HOST" "/opt/mjolnir/scripts/operator-curl.sh -sS --max-time 15 http://127.0.0.1:4000$1"; }

case "$CMD" in

verify)
  echo "==> Host: $HOST"
  origin_ip="$(connect_ip_for_ssh_target "$HOST")" || { echo "could not resolve $HOST to an IPv4 address"; exit 1; }
  echo "==> Origin address: $origin_ip"

  apps_json="$(api /api/apps)" || { echo "could not reach API"; exit 1; }
  routes="$(ssh "$HOST" "cat $ROUTES")"

  # macOS ships bash 3.2 -- no mapfile, and empty-array expansion trips `set -u`.
  # A tmp file + while-read keeps this portable.
  tmp="$(mktemp -t mjolnir-smoke.XXXXXX)"
  trap 'rm -f "$tmp"' EXIT
  echo "$apps_json" | jq -r '.apps[] | select(.custom_domain != null) | "\(.app_name)\t\(.custom_domain)\t\(.backend)"' > "$tmp"

  if [ ! -s "$tmp" ]; then
    echo "No apps with a custom_domain registered — nothing to verify."
    exit 0
  fi

  while IFS="$(printf '\t')" read -r app domain backend; do
    [ -z "$domain" ] && continue
    echo "==> $app -> $domain"

    exp="$(expectation_for "$app")"
    path="$(printf '%s\n' "$exp" | sed -n '1p')"
    want="$(printf '%s\n' "$exp" | sed -n '2p')"

    # 1. The reconciler emitted a route. Absent => the apex fell out of :gateway_apexes.
    if printf '%s\n' "$routes" | route_matches "$domain"; then
      ok "route present (backend $backend)"
    else
      bad "NO route for $domain in $ROUTES — apex likely missing from :gateway_apexes; try: $0 restore-apex $domain"
    fi

    # 2. Origin serves. -k is required; see header.
    code="$(curl -sSk -o /dev/null -w '%{http_code}' --resolve "$domain:443:${origin_ip}" "https://$domain$path" --max-time 15 2>/dev/null)"
    [ "$code" = "$want" ] && ok "origin $want $path" || bad "origin returned $code (wanted $want $path)"

    # 3. Correct cert, asserted via SAN not issuer; see header.
    san="$(echo | openssl s_client -connect "${origin_ip}:443" -servername "$domain" 2>/dev/null | openssl x509 -noout -ext subjectAltName 2>/dev/null)"
    case "$san" in
      *"DNS:$domain"*) ok "cert SAN covers $domain" ;;
      "")              bad "no cert served for $domain — gateway down?" ;;
      *)               bad "cert served does not cover $domain: $san" ;;
    esac

    # 4. The path a real visitor takes (through Cloudflare, publicly-trusted edge cert).
    code="$(curl -sS -o /dev/null -w '%{http_code}' "https://$domain$path" --max-time 15 2>/dev/null)"
    [ "$code" = "$want" ] && ok "public $want $path" || bad "public returned $code (wanted $want $path)"
  done < "$tmp"

  # 5. ACME rate-limit tripwire.
  echo "==> ACME cache"
  fp="$(ssh "$HOST" "openssl x509 -in $ACME -noout -fingerprint -sha256" | sed 's/.*=//')"
  exp="$(ssh "$HOST" "openssl x509 -in $ACME -noout -enddate" | sed 's/.*=//')"
  base="$(ssh "$HOST" "cat $STATE/acme-fingerprint 2>/dev/null" || true)"
  if [ -z "$base" ]; then
    note "no baseline recorded (run '$0 snapshot'); expires $exp"
  elif [ "$fp" = "$base" ]; then
    ok "cert unchanged (expires $exp)"
  else
    bad "ACME cert CHANGED — gateway re-issued and burned LE quota. was $base now $fp"
  fi

  echo
  [ "$fail" -eq 0 ] && echo "All checks passed." || echo "FAILURES above."
  exit "$fail"
  ;;

snapshot)
  ssh "$HOST" "
    mkdir -p $STATE
    cp -a $ROUTES $STATE/apps.toml
    openssl x509 -in $ACME -noout -fingerprint -sha256 | sed 's/.*=//' > $STATE/acme-fingerprint
    echo 'baseline saved:'; ls -la $STATE"
  ;;

restore-apex)
  apex="${APEX_ARG:-}"
  [ -z "$apex" ] && { echo "usage: $0 restore-apex <apex>" >&2; exit 2; }
  # render_and_reload/1 takes :apexes explicitly, so this works even on an older
  # orchestrator build that cannot read MJOLNIR_GATEWAY_APEXES. put_env keeps it in place
  # for later reconciler runs until the next restart -- persist it in /etc/mjolnir/env to
  # make it durable.
  cur="$(rpc 'Application.get_env(:mjolnir, :gateway_apexes) |> inspect() |> IO.puts()' | tr -d '\r')"
  echo "current: $cur"
  new="$(echo "$cur" | sed "s/\]$/, \"$apex\"]/")"
  rpc "Application.put_env(:mjolnir, :gateway_apexes, $new)"
  rpc "Mjolnir.Gateway.Routes.render_and_reload(apexes: $new) |> inspect(pretty: true) |> IO.puts()"
  echo "NOTE: persist it — add a [[domain]] for $apex in /etc/mjolnir/gateway.toml and reload the gateway"
  ;;

restore-routes)
  ssh "$HOST" "
    [ -f $STATE/apps.toml ] || { echo 'no snapshot — run: $0 snapshot' >&2; exit 1; }
    cp -a $STATE/apps.toml $ROUTES
    systemctl reload mjolnir-gateway
    echo 'restored + reloaded:'; cat $ROUTES"
  ;;

*)
  echo "usage: $0 {verify|snapshot|restore-apex <apex>|restore-routes} [--host TARGET] [--path PATH] [--status CODE] [--expect APP=PATH:CODE]" >&2; exit 2 ;;
esac
