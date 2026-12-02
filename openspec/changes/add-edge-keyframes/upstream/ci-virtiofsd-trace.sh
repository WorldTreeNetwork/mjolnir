#!/bin/bash
# One reconstructed virtiofsd startup trace. No privilege change.
# Virtiofsd itself is limited to 30 seconds. The container deadline is outside.
exec > /opt/out/trace-run.log 2>&1
set +e
date -u +"START %Y-%m-%dT%H:%M:%SZ"
echo "DEADLINE_VIRTIOFSD_S 30"
echo "LABEL reconstructed; original container 8d8e48842f73 was removed"
echo "--- pid1 context ---"
tr "\0" " " < /proc/1/cmdline
echo
grep -E "^(Name|Uid|Gid|CapInh|CapPrm|CapEff|CapBnd|CapAmb|NoNewPrivs|Seccomp):" /proc/1/status
echo "--- uid_map ---"
cat /proc/1/uid_map
echo "--- gid_map ---"
cat /proc/1/gid_map
echo "--- ns ---"
ls -l /proc/1/ns
if ! command -v strace >/dev/null 2>&1; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq
  apt-get install -y -qq strace
fi
if ! command -v strace >/dev/null 2>&1; then
  echo TRACE_TOOL_UNAVAILABLE
  date -u +"END %Y-%m-%dT%H:%M:%SZ"
  exit 3
fi
bin=/nix/store/vm4ziscmwpi3bj0pb4irs1qyir3jggzd-virtiofsd-1.14.0/bin/virtiofsd
test -x "$bin"
mkdir -p /tmp/vfsock
# Same argv shape as run_virtiofsd_qemu for the nix-store share:
# tag nix-store, cache always, writable false => --readonly.
timeout --signal=TERM --kill-after=5 30 \
  strace -f -s 240 -o /opt/out/strace.txt \
  -e trace=capget,capset,prctl,unshare,setns,bind,listen,socket,connect,getsockname \
  "$bin" \
  --socket-path=/tmp/vfsock/nix-store \
  --shared-dir=/nix/store \
  --readonly \
  --sandbox=none \
  --seccomp=none \
  --cache=always \
  --no-announce-submounts \
  --translate-uid=host:65534:0:1 \
  --translate-gid=host:65534:0:1
echo "VIRTIOFSD_WAIT_STATUS $?"
if [ -S /tmp/vfsock/nix-store ]; then echo SOCKET_EXISTS; else echo SOCKET_ABSENT; fi
ls -l /tmp/vfsock || true
wc -c /opt/out/strace.txt 2>/dev/null
date -u +"END %Y-%m-%dT%H:%M:%SZ"
