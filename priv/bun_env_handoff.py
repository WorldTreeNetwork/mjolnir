"""One-shot environment handoff for a bun-microkernel guest.

Run by Mjolnir.BunMicrokernel.EnvHandoff as an Erlang port with {packet, 4}.

argv: api_socket listen_path vmm_exe slice scope deadline_ms

stdin:  one packet, the already-encoded environment frame. It is never in
        argv, a file or a log line.
stdout: packets of ASCII status, never values:
        "armed <pid>"          identity pinned and listener bound
        "rejected_peer <pid>"  a connection from another process; still armed
        "delivered"            frame sent; listener already closed and unlinked
        "error <code>"         nothing (more) will be sent

Identity: the Cloud Hypervisor process is the peer of a connection to its API
Unix socket. Its pidfd (SO_PEERPIDFD, else pidfd_open plus a second peer check)
is held for the whole handoff. It must run the configured executable, have this
process's UID, and sit in the exact scope inside the expected slice. The scope
wrapper (bash) and the scope's MainPID are never the identity.

Delivery: the listener is <vsock uds>_5100, the path Cloud Hypervisor connects
to when the guest dials host CID 2 port 5100. An accepted connection whose
SO_PEERCRED pid or uid differs from the pinned VMM is closed without consuming
the shot. Before the frame is written, the listener is closed and unlinked.
One absolute monotonic deadline covers accept and write. EOF on stdin (the
controller cancelled or died) and the VMM exiting both discard the frame.
"""

import os
import select
import socket
import stat
import struct
import sys
import time

SO_PEERPIDFD = getattr(socket, "SO_PEERPIDFD", 77)


def out(msg):
    data = msg.encode("ascii")
    os.write(1, struct.pack("!I", len(data)) + data)


def fail(code):
    out("error " + code)
    sys.exit(3)


def read_exact(fd, n, deadline):
    buf = b""
    while len(buf) < n:
        left = deadline - time.monotonic()
        if left <= 0:
            fail("timeout")
        r, _, _ = select.select([fd], [], [], left)
        if not r:
            fail("timeout")
        chunk = os.read(fd, n - len(buf))
        if not chunk:
            fail("cancelled")
        buf += chunk
    return buf


def peer_cred(sock):
    pid, uid, _gid = struct.unpack("3i", sock.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
    return pid, uid


def pidfd_alive(pidfd):
    r, _, _ = select.select([pidfd], [], [], 0)
    return not r


def connect_api(path):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.settimeout(2)
    s.connect(path)
    return s


def pin_vmm(api_socket, exe, slice_name, scope):
    try:
        s = connect_api(api_socket)
    except OSError:
        fail("api_socket_unavailable")
    with s:
        pid, uid = peer_cred(s)
        pidfd = None
        try:
            pidfd = s.getsockopt(socket.SOL_SOCKET, SO_PEERPIDFD)
        except OSError:
            pidfd = None
    if pidfd is None:
        try:
            pidfd = os.pidfd_open(pid)
        except OSError:
            fail("vmm_gone")
        # The pid could have been reused between the two calls. Ask again.
        try:
            with connect_api(api_socket) as again:
                if peer_cred(again)[0] != pid:
                    fail("vmm_identity_changed")
        except OSError:
            fail("api_socket_unavailable")
    if uid != os.geteuid():
        fail("vmm_uid_mismatch")
    try:
        real = os.readlink("/proc/%d/exe" % pid)
    except OSError:
        fail("vmm_gone")
    if real != os.path.realpath(exe):
        fail("vmm_exe_mismatch")
    try:
        with open("/proc/%d/cgroup" % pid) as f:
            lines = f.read().splitlines()
    except OSError:
        fail("vmm_gone")
    unified = [l[3:] for l in lines if l.startswith("0::")]
    if len(unified) != 1:
        fail("vmm_cgroup_unknown")
    parts = unified[0].rstrip("/").split("/")
    if len(parts) < 2 or parts[-2:] != [slice_name, scope]:
        fail("vmm_scope_mismatch")
    # The checks above read /proc by pid; the pidfd proves it is still the one.
    if not pidfd_alive(pidfd):
        fail("vmm_gone")
    return pid, pidfd


def check_parent(listen_path):
    parent = os.path.dirname(listen_path)
    st = os.lstat(parent)
    if not stat.S_ISDIR(st.st_mode) or st.st_uid != os.geteuid() or stat.S_IMODE(st.st_mode) != 0o700:
        fail("listen_dir_not_private")


def main():
    api_socket, listen_path, exe, slice_name, scope, deadline_ms = sys.argv[1:7]
    deadline = time.monotonic() + int(deadline_ms) / 1000.0
    (length,) = struct.unpack("!I", read_exact(0, 4, deadline))
    if length < 10 or length > 65536 + 8:
        fail("bad_frame")
    frame = read_exact(0, length, deadline)

    pid, pidfd = pin_vmm(api_socket, exe, slice_name, scope)
    check_parent(listen_path)

    try:
        os.unlink(listen_path)
    except FileNotFoundError:
        pass
    old_umask = os.umask(0o177)
    listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        listener.bind(listen_path)
    finally:
        os.umask(old_umask)
    os.chmod(listen_path, 0o600)
    bound_ino = os.lstat(listen_path).st_ino
    listener.listen(8)
    listener.setblocking(False)

    def unlink_listener():
        try:
            listener.close()
        except OSError:
            pass
        try:
            if os.lstat(listen_path).st_ino == bound_ino:
                os.unlink(listen_path)
        except OSError:
            pass

    try:
        out("armed %d" % pid)
        while True:
            left = deadline - time.monotonic()
            if left <= 0:
                fail("timeout")
            r, _, _ = select.select([listener, 0, pidfd], [], [], left)
            if 0 in r:
                # The controller never writes again: readable means EOF.
                fail("cancelled")
            if pidfd in r:
                fail("vmm_exit")
            if listener not in r:
                continue
            try:
                conn, _ = listener.accept()
            except BlockingIOError:
                continue
            peer_pid, peer_uid = peer_cred(conn)
            if peer_pid != pid or peer_uid != os.geteuid() or not pidfd_alive(pidfd):
                conn.close()
                out("rejected_peer %d" % peer_pid)
                continue
            # Claimed. Nothing else may connect from here on.
            unlink_listener()
            left = deadline - time.monotonic()
            if left <= 0:
                conn.close()
                fail("timeout")
            conn.settimeout(left)
            try:
                conn.sendall(frame)
                conn.shutdown(socket.SHUT_WR)
            except (OSError, socket.timeout):
                conn.close()
                fail("write_failed")
            conn.close()
            out("delivered")
            return 0
    finally:
        unlink_listener()


if __name__ == "__main__":
    try:
        sys.exit(main())
    except SystemExit:
        raise
    except BaseException as e:  # never print a traceback: it could hold frame bytes
        try:
            out("error internal_" + type(e).__name__)
        except OSError:
            pass
        os._exit(4)
