#!/bin/bash
# mjolnir-d1v0: split route records, SSH alias resolution, per-app expectations.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
export SMOKE_CUSTOM_DOMAIN_LIB=1
# shellcheck source=smoke-custom-domain.sh
source "$ROOT/smoke-custom-domain.sh"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

routes='
[[route]]
apex      = "example.com"
subdomain = "shop"

[[route]]
apex      = "apex.example"
subdomain = ""
'
printf '%s\n' "$routes" | route_matches "shop.example.com"
if printf '%s\n' "$routes" | route_matches "shop.example.com.missing"; then
  echo "unexpected full-string match" >&2
  exit 1
fi
printf '%s\n' "$routes" | route_matches "apex.example"
if printf '%s\n' 'hostname = "shop.example.com"' | route_matches "shop.example.com"; then
  echo "a single hostname string is not a route" >&2
  exit 1
fi

cat > "$tmp/ssh" << 'EOF'
#!/bin/bash
if [[ "$1" == "-G" ]]; then
  echo "hostname 203.0.113.10"
  exit 0
fi
exit 1
EOF
chmod +x "$tmp/ssh"
PATH="$tmp:$PATH"
[[ "$(connect_ip_for_ssh_target "root@mjolnir")" == "203.0.113.10" ]]
[[ "$(connect_ip_for_ssh_target "root@198.51.100.4")" == "198.51.100.4" ]]

cat > "$tmp/ssh" << 'EOF'
#!/bin/bash
echo "hostname origin.example"
EOF
chmod +x "$tmp/ssh"
cat > "$tmp/python3" << 'EOF'
#!/bin/bash
echo 198.51.100.8
EOF
chmod +x "$tmp/python3"
[[ "$(connect_ip_for_ssh_target "mjolnir")" == "198.51.100.8" ]]

EXPECT_PATH="/"
EXPECT_STATUS="200"
EXPECT_FILE="$tmp/expect"
printf '%s\n' 'zine=/healthz:404' > "$EXPECT_FILE"
exp="$(expectation_for zine)"
[[ "$(printf '%s\n' "$exp" | sed -n '1p')" == "/healthz" ]]
[[ "$(printf '%s\n' "$exp" | sed -n '2p')" == "404" ]]
exp="$(expectation_for other)"
[[ "$(printf '%s\n' "$exp" | sed -n '1p')" == "/" ]]
[[ "$(printf '%s\n' "$exp" | sed -n '2p')" == "200" ]]
echo "smoke-custom-domain_test ok"
