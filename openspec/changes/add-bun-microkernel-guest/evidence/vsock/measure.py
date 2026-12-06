"""Run inside sudo unshare -n. Arguments: bun-microkernel checkout, private work directory."""
import concurrent.futures
import hashlib
import http.client
import json
import os
from pathlib import Path
import random
import re
import secrets
import socket
import statistics
import struct
import subprocess
import sys
import tempfile
import time

src, work = map(Path, sys.argv[1:3])
sys.path.insert(0, str(src / "verification"))
from agent_client import wait_for_ping

assert os.readlink("/proc/self/ns/net") != os.readlink("/proc/1/ns/net")
os.umask(0o077)
blacklist = re.search(r"^INITCALL_BLACKLIST_DEFAULT=(.+)$",
                      (src / "scripts/defaults.sh").read_text(), re.M)[1]
for lane in [1, 2]:
    for args in [["tuntap", "add", f"tap{lane}", "mode", "tap"],
                 ["addr", "add", f"10.204.{lane}.1/24", "dev", f"tap{lane}"],
                 ["link", "set", f"tap{lane}", "up"]]:
        subprocess.run(["ip", *args], check=True)

    if os.environ.get("SPIKE_STATIC_NEIGHBOR"):
        subprocess.run(["ip", "neigh", "replace", f"10.204.{lane}.2", "lladdr",
                        f"02:aa:bb:cc:dd:0{lane}", "nud", "permanent", "dev", f"tap{lane}"], check=True)

def deliver(listener, endpoint, pid, frame, deadline, stall=False):
    while time.monotonic() < deadline:
        conn, _ = listener.accept()
        with conn:
            peer_pid, peer_uid, _ = struct.unpack("3i", conn.getsockopt(
                socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
            if (peer_pid, peer_uid) != (pid, os.geteuid()):
                continue
            listener.close()
            endpoint.unlink()
            if stall:
                # The guest has a one-second receive timeout.
                time.sleep(1.5)
                return
            conn.sendall(frame)
            return
    raise TimeoutError("guest did not claim its fixture")

def boot(mode, lane=1, fault=None):
    nonce = secrets.token_hex(32).encode()
    frame = struct.pack("!I", len(nonce)) + nonce
    expected = hashlib.sha256(nonce).digest().hex().encode() if mode != "none" else b"absent"
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        tmp = Path(tmp)
        serial, uds = tmp/"serial", tmp/"v"
        endpoint = tmp/"v_5100"
        guest = f"10.204.{lane}.2"
        cmdline = (f"console=ttyS0 reboot=k panic=1 quiet root=/dev/pmem0 rw rootfstype=ext4 "
                   f"rootflags=dax init=/init initcall_blacklist={blacklist} "
                   f"ip={guest}::10.204.{lane}.1:255.255.255.0::eth0:off "
                   f"BUN_APP=/app/spike.js SPIKE_MODE={mode}")
        args = ["cloud-hypervisor", "--kernel", "/var/lib/mjolnir/vmlinux-ch",
                "--memory", "size=128M", "--cpus", "boot=1", "--vsock", f"cid=3,socket={uds}",
                "--net", f"tap=tap{lane},mac=02:aa:bb:cc:dd:0{lane}", "--pmem",
                f"file={work}/root.ext4,discard_writes=on", "--serial", f"file={serial}",
                "--console", "off", "--cmdline", cmdline]
        if affinity := os.environ.get("SPIKE_VMM_CPUS"):
            args = ["taskset", "-c", affinity, *args]
        start = time.monotonic_ns()
        listener = None
        stranger = None
        if mode == "vsock" and fault != "missing":
            listener = socket.socket(socket.AF_UNIX)
            listener.settimeout(4)
            listener.bind(str(endpoint))
            listener.listen()
            if fault == "wrong-peer":
                stranger = socket.socket(socket.AF_UNIX)
                stranger.connect(str(endpoint))
        if mode == "blk":
            path = tmp/"fixture"
            with path.open("wb") as f:
                f.write(frame)
                f.truncate(2 << 20)
            args.extend(["--disk", f"path={path},readonly=on,image_type=raw"])
        try:
            with subprocess.Popen(args, stderr=subprocess.DEVNULL) as vm:
                try:
                    if listener:
                        data = {"truncated": frame[:9], "bad-length": bytes(4)+nonce,
                                "bad-value": frame[:4]+b"!"*64}.get(fault, frame)
                        deliver(listener, endpoint, vm.pid, data, time.monotonic()+4, fault == "stalled")
                        if stranger:
                            assert stranger.recv(1) == b""
                        assert not endpoint.exists()
                    if fault in ("truncated", "bad-length", "bad-value", "missing", "stalled"):
                        vm.wait(timeout=6)
                        assert b"bun-microkernel: exit 78" in serial.read_bytes()
                        return
                    ping, _ = wait_for_ping(uds, 4)
                    assert ping.get("agent") == "boot", ping
                    deadline = time.monotonic()+4
                    while True:
                        c = http.client.HTTPConnection(guest, 3000, timeout=.05)
                        try:
                            c.request("GET", "/")
                            reply = c.getresponse()
                            assert reply.status == 200 and reply.read() == expected
                            break
                        except OSError:
                            if time.monotonic() > deadline:
                                raise
                            time.sleep(.001)
                        finally:
                            c.close()
                    ms = (time.monotonic_ns()-start)/1e6
                    assert nonce not in serial.read_bytes()
                    assert nonce not in Path(f"/proc/{vm.pid}/cmdline").read_bytes()
                    return ms
                finally:
                    if vm.poll() is None:
                        vm.terminate()
                        try:
                            vm.wait(timeout=2)
                        except subprocess.TimeoutExpired:
                            vm.kill()
        finally:
            if listener:
                listener.close()
            if stranger:
                stranger.close()

for fault in ["stalled","missing","truncated","bad-length","bad-value","wrong-peer"]:
    boot("vsock", fault=fault)
    print("pass", fault, flush=True)
with concurrent.futures.ThreadPoolExecutor(2) as pool:
    both = [pool.submit(boot, "vsock", i) for i in (1, 2)]
    for task in both:
        task.result()
print("pass simultaneous VMs with independent fixtures", flush=True)

if os.environ.get("SPIKE_SECURITY_ONLY"):
    sys.exit(0)

# Balanced, randomized order including a second unchanged baseline for noise.
rng = random.Random(int(os.environ.get("SPIKE_SEED", "80")))
modes = ["ref", "ref2", "vsock", "blk"]
for mode in modes:
    boot("none" if mode.startswith("ref") else mode)
rows = []
for block in range(int(os.environ.get("SPIKE_BLOCKS", "6"))):
    rng.shuffle(modes)
    for i in range(4):
        order = modes[i:]+modes[:i]
        row = {m:boot("none" if m.startswith("ref") else m) for m in order}
        rows.append(row)
(work/"samples.json").write_text(json.dumps(rows,indent=2)+"\n")
for a,b in [("ref","ref2"),("ref","vsock"),("ref","blk"),("blk","vsock")]:
    pct = [100*(r[b]/r[a]-1) for r in rows]
    print(a,b,"median ms",*[statistics.median(r[m] for r in rows) for m in (a,b)],
          "median paired percent",statistics.median(pct),
          "twice median absolute percent",2*statistics.median(map(abs,pct)))
