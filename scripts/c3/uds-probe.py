#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# R2 identity probe (add-call-e2ee C3). Run ONLY under `setpriv --reuid=U --regid=G --clear-groups`
# by test/mjolnir/call_ingress_linux_custody_test.exs. Prints exactly one JSON line; never raises.
# Ops:
#   whoami                         uid/gid/groups of this process (proves setpriv applied)
#   get    <sock> <host> <target>  connect, send one GET, return status line + body length
#   stat   <path>                  lstat
#   create <dir>                   create a file inside dir (O_CREAT|O_EXCL)
#   unlink <path>                  unlink
#   rename <path>                  rename path -> path + ".moved"
# Standard library only; -I isolates it from the caller's environment and cwd.
import errno, json, os, socket, sys


def out(ok, **kw):
    print(json.dumps({"op": sys.argv[1] if len(sys.argv) > 1 else None, "ok": ok, **kw}, sort_keys=True))
    sys.exit(0)


def fail(e):
    out(False, errno=errno.errorcode.get(e.errno, str(e.errno)) if isinstance(e, OSError) else None, error=type(e).__name__)


op, args = sys.argv[1], sys.argv[2:]
try:
    if op == "whoami":
        out(True, uid=os.getuid(), euid=os.geteuid(), gid=os.getgid(), egid=os.getegid(), groups=sorted(os.getgroups()))
    elif op == "get":
        path, host, target = args
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(5)
        s.connect(path)
        s.sendall(f"GET {target} HTTP/1.1\r\nhost: {host}\r\nconnection: close\r\n\r\n".encode())
        buf = b""
        while True:
            chunk = s.recv(65536)
            if not chunk:
                break
            buf += chunk
        head, _, body = buf.partition(b"\r\n\r\n")
        out(True, status=head.split(b"\r\n", 1)[0].decode("latin-1"), body_len=len(body))
    elif op == "stat":
        st = os.lstat(args[0])
        out(True, mode=oct(st.st_mode), uid=st.st_uid, gid=st.st_gid)
    elif op == "create":
        fd = os.open(os.path.join(args[0], "probe-created"), os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
        os.close(fd)
        out(True)
    elif op == "unlink":
        os.unlink(args[0])
        out(True)
    elif op == "rename":
        os.rename(args[0], args[0] + ".moved")
        out(True)
    else:
        out(False, error="unknown op")
except Exception as e:  # noqa: BLE001 — report, never raise
    fail(e)
