"""Hold a core-scheduling cookie for as long as stdin stays open.

Run by Mjolnir.CoreSchedCookie. While any long-lived process holds a cookie,
the kernel keeps core scheduling switched on, so a Cloud Hypervisor launch
(core_scheduling=vm by default) does not pay to switch it on each time.

Prints one line: "held", or "unsupported <reason>" and exits 0.
"""
import ctypes
import os
import sys

PR_SCHED_CORE = 62
PR_SCHED_CORE_CREATE = 1
PR_SCHED_CORE_SCOPE_THREAD = 0

libc = ctypes.CDLL(None, use_errno=True)
libc.prctl.argtypes = [ctypes.c_int, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_ulong]
rc = libc.prctl(PR_SCHED_CORE, PR_SCHED_CORE_CREATE, 0, PR_SCHED_CORE_SCOPE_THREAD, 0)
if rc != 0:
    sys.stdout.write("unsupported %s\n" % os.strerror(ctypes.get_errno()))
    sys.stdout.flush()
    sys.exit(0)
sys.stdout.write("held\n")
sys.stdout.flush()
while os.read(0, 4096):
    pass
