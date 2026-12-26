#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Call ingress socket custody under the SHIPPED mjolnir.service (release-readiness audit G1).
#
#   scripts/test-call-ingress-unit.sh        needs docker; runs on Linux or a Mac
#
# Boots systemd in a throwaway privileged container, installs systemd/mjolnir.service unchanged
# except for a drop-in ExecStart, and runs the real Mjolnir.CallIngress.{Config,Custody} modules
# inside that unit's sandbox. Nothing on the host is read outside this checkout, and no host
# service or path is touched. It does not run the controller release, Postgres or the gateway:
# the Postgres chown of /run/mjolnir is reproduced with chown, the gateway by its uid and gid.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
IMAGE=mjolnir-call-unit-test
NAME="mjolnir-call-unit-test-$$"
command -v docker >/dev/null || { echo 'test-call-ingress-unit: docker is required' >&2; exit 2; }
docker build -q -t "$IMAGE" - >/dev/null <<'DOCKER'
FROM ubuntu:24.04
RUN apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq systemd python3 util-linux elixir >/dev/null
CMD ["/lib/systemd/systemd"]
DOCKER
trap 'docker rm -f "$NAME" >/dev/null 2>&1 || true' EXIT
docker run -d --name "$NAME" --privileged --cgroupns=private --tmpfs /run --tmpfs /tmp \
    -v "$ROOT:/src:ro" "$IMAGE" >/dev/null
# From a file, not stdin: elixirc reads stdin and would swallow the rest of the script.
docker exec -i "$NAME" bash -c 'cat > /root/checks.sh' <<'IN'
set -euo pipefail
for _ in $(seq 60); do
    state="$(systemctl is-system-running 2>/dev/null || true)"
    [[ "$state" == running || "$state" == degraded ]] && break
    sleep 0.5
done
systemctl --version | head -1
groupadd -g 991 mjolnir; useradd -u 991 -g 991 mjolnir 2>/dev/null
useradd -u 992 mjolnir_pg 2>/dev/null; useradd -u 993 stranger 2>/dev/null
mkdir -p /opt/mjolnir/ebin /etc/mjolnir /var/lib/mjolnir /etc/systemd/system/mjolnir.service.d
touch /etc/mjolnir/env
# call_page.ex names this struct in a match; Config only needs parse_origin/1 from that module.
echo 'defmodule Jason.DecodeError, do: defexception [:message]' > /opt/mjolnir/stub.ex
elixirc -o /opt/mjolnir/ebin /opt/mjolnir/stub.ex /src/lib/mjolnir/call_page.ex /src/lib/mjolnir/call_ingress/config.ex \
    /src/lib/mjolnir/call_ingress/custody.ex 2>/dev/null
cat > /opt/mjolnir/drive.exs <<'EX'
alias Mjolnir.CallIngress.{Config, Custody}
path = File.read!("/etc/mjolnir/socket") |> String.trim()
if File.exists?("/etc/mjolnir/pg-chown"), do: {_, 0} = System.cmd("chown", ["-R", "mjolnir_pg:mjolnir_pg", "/run/mjolnir"])
{:ok, cfg} = Config.load(call_origin: "https://call.example.test", call_tls_ingress_socket: path,
  call_tls_ingress_owner: "0", call_tls_ingress_group: "991")
before =
  case File.lstat(cfg.dir) do
    {:ok, st} -> "#{st.uid}:#{st.gid} #{Integer.to_string(Bitwise.band(st.mode, 0o7777), 8)}"
    {:error, e} -> to_string(e)
  end
File.write!("/var/lib/mjolnir/before", before)
result =
  with :ok <- Custody.prepare(cfg),
       {:ok, _} <- :gen_tcp.listen(0, [:binary, ifaddr: {:local, path}, active: false]),
       {:ok, _} <- Custody.seal(cfg), do: :sealed
File.write!("/var/lib/mjolnir/result.tmp", inspect(result))
# Which process produced the result: written first, so a result always has its own pid beside it.
File.write!("/var/lib/mjolnir/result.pid", System.pid())
File.rename!("/var/lib/mjolnir/result.tmp", "/var/lib/mjolnir/result")
Process.sleep(:infinity)
EX
cat > /etc/systemd/system/mjolnir.service.d/test.conf <<'D'
[Service]
ExecStart=
ExecStart=/usr/bin/elixir -pa /opt/mjolnir/ebin /opt/mjolnir/drive.exs
ExecStop=
D
fail=0
check() { if [[ "$2" == "$3" ]]; then echo "ok   $1: $2"; else echo "FAIL $1: got '$2', want '$3'"; fail=1; fi; }
start() { # socket path -> custody result
    rm -f /var/lib/mjolnir/result
    echo "$1" > /etc/mjolnir/socket
    systemctl daemon-reload; systemctl reset-failed mjolnir 2>/dev/null || true
    systemctl restart mjolnir
    for _ in $(seq 60); do [[ -f /var/lib/mjolnir/result ]] && break; sleep 0.5; done
    RESULT="$(cat /var/lib/mjolnir/result 2>/dev/null || echo 'no result')"
}
connect() { setpriv --reuid="$1" --regid="$1" --clear-groups python3 -I -c '
import socket
try: socket.socket(socket.AF_UNIX).connect("/run/mjolnir-call/ingress.sock"); print("connected")
except OSError as e: print(type(e).__name__)'; }

cp /src/systemd/mjolnir.service /etc/systemd/system/mjolnir.service
touch /etc/mjolnir/pg-chown
start /run/mjolnir-call/ingress.sock
check 'systemd provides the directory before the controller runs' "$(cat /var/lib/mjolnir/before)" '0:0 750'
check 'shipped unit, documented path' "$RESULT" ':sealed'
check 'directory' "$(stat -c '%u:%g %a' /run/mjolnir-call)" '0:991 750'
check 'socket' "$(stat -c '%u:%g %a' /run/mjolnir-call/ingress.sock)" '0:991 660'
check '/run/mjolnir still goes to Postgres' "$(stat -c '%U' /run/mjolnir)" mjolnir_pg
check 'gateway uid' "$(connect 991)" connected
check 'unrelated uid' "$(connect 993)" PermissionError
start /run/mjolnir-call/ingress.sock
check 'restart seals again' "$RESULT" ':sealed'
# A kill: systemd restarts the unit on its own (Restart=always, RestartSec=5). The result checked
# below has to come from the NEW process, so the old result is removed first and the wait has to
# see a new result written by another pid. A wait that runs out is a failure, not a pass on
# whatever is lying around (call delivery review 2026-12-26, finding 11).
killed="$(cat /var/lib/mjolnir/result.pid)"
check 'the result before the kill came from the unit main process' "$killed" "$(systemctl show mjolnir -p MainPID --value)"
rm -f /var/lib/mjolnir/result
systemctl kill -s KILL mjolnir
waited='timed out'
for _ in $(seq 120); do
    if [[ -f /var/lib/mjolnir/result && "$(cat /var/lib/mjolnir/result.pid 2>/dev/null)" != "$killed" \
          && "$(systemctl show mjolnir -p NRestarts --value)" != 0 && -S /run/mjolnir-call/ingress.sock ]]; then
        waited='new process'; break
    fi
    sleep 0.5
done
check 'after a kill, systemd started a new process that reported' "$waited" 'new process'
check 'after a kill, the new result came from the new main process' "$(cat /var/lib/mjolnir/result.pid 2>/dev/null)" "$(systemctl show mjolnir -p MainPID --value)"
check 'after a kill, systemd restart seals again' "$(cat /var/lib/mjolnir/result 2>/dev/null) $(stat -c '%u:%g %a' /run/mjolnir-call)" ':sealed 0:991 750'
check 'after a kill, socket' "$(stat -c '%u:%g %a' /run/mjolnir-call/ingress.sock)" '0:991 660'
# Fresh connections, made after the restart, to the new listener.
check 'after a kill, gateway uid connects again' "$(connect 991)" connected
check 'after a kill, unrelated uid is still refused' "$(connect 993)" PermissionError

# Controls: the paths the runbook used to name are refused, and custody is what refuses them.
start /run/mjolnir/call-ingress.sock
check 'control, socket in /run/mjolnir' "$RESULT" '{:error, :dir_unsafe}'
start /run/mjolnir/call/ingress.sock
check 'control, directory below /run/mjolnir' "$RESULT" '{:error, {:untrusted_ancestor, "/run/mjolnir"}}'
systemctl stop mjolnir
check 'stop removes the directory' "$(ls -d /run/mjolnir-call 2>/dev/null || echo gone)" gone
sed -i 's/^RuntimeDirectory=.*/RuntimeDirectory=mjolnir/' /etc/systemd/system/mjolnir.service
# Without the entry nothing provides the directory. Whether custody could then create it itself
# depends on systemd: /run stays writable on 255 only because ProtectControlGroups=true implies
# MountAPIVFS=. So the control is the missing directory, not a failed start.
start /run/mjolnir-call/ingress.sock
check 'control, unit without mjolnir-call' "$(cat /var/lib/mjolnir/before)" enoent
echo "checks complete: failures=$fail"
IN
OUT="$(docker exec "$NAME" bash /root/checks.sh </dev/null 2>&1 | tee /dev/stderr)"
# The last line, not the exit code alone: a run cut short must not pass.
[[ "$(tail -1 <<<"$OUT")" == 'checks complete: failures=0' ]] || { echo 'test-call-ingress-unit: FAIL' >&2; exit 1; }
echo 'test-call-ingress-unit: PASS'
