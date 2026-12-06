"""Run with sudo unshare -n python3 measure.py BUN_CHECKOUT PRIVATE_IMAGE_DIR."""
import ctypes
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import socket
import struct
import subprocess
import sys
import tempfile
import time

src, work = map(Path, sys.argv[1:])
sys.path.insert(0, str(src / "verification"))
from agent_client import wait_for_ping

assert os.readlink("/proc/self/ns/net") != os.readlink("/proc/1/ns/net")
os.umask(0o077)
# Hold a core-scheduling cookie, as the proposed controller does.
libc = ctypes.CDLL(None, use_errno=True)
assert libc.prctl(62, 1, 0, 0, 0) == 0, ctypes.get_errno()
blacklist = re.search(r"^INITCALL_BLACKLIST_DEFAULT=(.+)$",
                      (src/"scripts/defaults.sh").read_text(), re.M)[1]
guest = "10.204.1.2"
def ip(*args):
    subprocess.run(["ip", *args], check=True)

def trial():
    ip("tuntap", "add", "tap0", "mode", "tap")
    ip("addr", "add", "10.204.1.1/24", "dev", "tap0")
    ip("link", "set", "tap0", "up")
    if os.getenv("H3_PRESET_NEIGHBOR") == "1":
        ip("neigh", "replace", guest, "lladdr", "02:aa:bb:cc:dd:01", "nud", "permanent", "dev", "tap0")
    try:
        with tempfile.TemporaryDirectory(dir=work) as tmp, socket.socket(socket.AF_UNIX) as listener:
            uds = Path(tmp)/"v"
            endpoint = Path(tmp)/"v_5100"
            listener.bind(str(endpoint))
            listener.listen()
            listener.settimeout(5)
            cmd = ["cloud-hypervisor", "--kernel", "/var/lib/mjolnir/vmlinux-ch",
                   "--cpus", "boot=1", "--memory", "size=256M",
                   "--vsock", f"cid=3,socket={uds}", "--pmem", f"file={work}/root.ext4,discard_writes=on",
                   "--net", "tap=tap0,mac=02:aa:bb:cc:dd:01", "--console", "off",
                   "--serial", f"file={tmp}/serial", "--cmdline",
                   f"console=ttyS0 reboot=k panic=1 quiet root=/dev/pmem0 rw rootfstype=ext4 rootflags=dax init=/init initcall_blacklist={blacklist} ip={guest}::10.204.1.1:255.255.255.0::eth0:off BUN_APP=/app/dist/server.js SPIKE_MODE=vsock"]
            start = time.monotonic_ns()
            def elapsed():
                return round((time.monotonic_ns()-start)/1e6, 3)
            with subprocess.Popen(cmd, stderr=subprocess.DEVNULL) as vm:
                try:
                    conn, _ = listener.accept()
                    with conn:
                        pid, uid, _ = struct.unpack("3i", conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
                        assert (pid, uid) == (vm.pid, os.geteuid())
                        listener.close()
                        endpoint.unlink()
                        conn.sendall(struct.pack("!I", 64) + secrets.token_hex(32).encode())
                    handoff = elapsed()
                    pong, _ = wait_for_ping(uds, 5)
                    assert pong.get("agent") == "boot"
                    agent = elapsed()
                    while True:
                        try:
                            client = socket.create_connection((guest, 3000), timeout=.01)
                            break
                        except OSError:
                            if elapsed() > 5000:
                                raise
                            time.sleep(.001)
                    with client:
                        ready = elapsed()
                        client.settimeout(1)
                        channel = http.client.HTTPConnection(guest, 3000, timeout=1)
                        channel.sock = client
                        channel.request("GET", "/guest")
                        response = channel.getresponse()
                        data = json.loads(response.read())
                        assert response.status == 200 and data["kind"] == "bun-microkernel" and data["ppid"] == 1
                        verified = elapsed()
                        channel.close()
                    return dict(handoff_ms=handoff, pong_ms=agent, ready_ms=ready, http_ms=verified)
                finally:
                    vm.terminate()
                    try:
                        vm.wait(timeout=2)
                    except subprocess.TimeoutExpired:
                        vm.kill()
    finally:
        ip("link", "del", "tap0")
for i in range(30):
    print(json.dumps(dict(trial=i+1, **trial())), flush=True)
