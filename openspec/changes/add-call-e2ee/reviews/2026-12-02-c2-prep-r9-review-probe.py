"""Reviewer-only boundary probes. No browser, Rust build, or production source edits.

Copies runner inputs to scratch to preserve the shared node_modules symlink.
The watchdog kills only the probe's new process group, including mock children.
"""
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[4]
BROWSER = ROOT / "clients/call-crypto/browser"


def run(label, command, cwd, timeout=100, env=None):
    p = subprocess.Popen(command, cwd=cwd, env=env, stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, text=True, start_new_session=True)
    expired = False
    try:
        out, _ = p.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        expired = True
        os.killpg(p.pid, signal.SIGKILL)
        out, _ = p.communicate()
    print(f"--- {label}: exit={p.returncode} watchdog={expired}", flush=True)
    print(out, flush=True)
    return p.returncode, expired, out


with tempfile.TemporaryDirectory(prefix="c2-r9-review-") as tmp:
    scratch = Path(tmp)
    for name in ("lib.sh", "i2-cross.sh", "drive.mjs", "events.mjs", "index.html", "runner.test.sh"):
        shutil.copyfile(BROWSER / name, scratch / name)
    env = dict(os.environ, TMPDIR=tmp, TEST_PORT="18998")
    rc, expired, _ = run("existing mocked-boundary suite", ["bash", "runner.test.sh"], scratch, env=env)
    assert rc == 0 and not expired

    # A live owned process that ignores TERM must not defeat failure cleanup.
    child = scratch / "ignore-term.py"
    child.write_text("import signal,time,pathlib,sys\nsignal.signal(signal.SIGTERM,signal.SIG_IGN)\npathlib.Path(sys.argv[1]).touch()\ntime.sleep(30)\n")
    cleanup = '''set -euo pipefail
source ./lib.sh
fresh_run
trap reap_owned EXIT
python3 ./ignore-term.py "$P/ready" & own mock $!
while [ ! -e "$P/ready" ]; do sleep 0.01; done
die "intentional setup failure"
'''
    rc, expired, out = run("failure cleanup ignores its bound", ["bash", "-c", cleanup], scratch, timeout=3, env=env)
    assert expired and "intentional setup failure" in out

    # Mock curl stalls, as a TCP peer accepting without responding would do.
    bindir = scratch / "bin"
    bindir.mkdir()
    curl = bindir / "curl"
    curl.write_text("#!/bin/bash\nexec sleep 30\n")
    curl.chmod(0o755)
    readiness = '''set -euo pipefail
source ./lib.sh
fresh_run
trap reap_owned EXIT
sleep 30 & own mock $!
wait_page mock http://127.0.0.1:1/index.html 1
'''
    rc, expired, _ = run("one-second page bound with stalled curl", ["bash", "-c", readiness], scratch,
                         timeout=3, env=dict(env, PATH=str(bindir) + os.pathsep + os.environ["PATH"]))
    assert expired

    # A server exiting normally before stop_owned is treated as successful teardown.
    early = '''set -euo pipefail
source ./lib.sh
fresh_run
trap reap_owned EXIT
(exit 0) & own vite $!
sleep 0.1
if alive vite; then exit 2; fi
echo "server is already dead before requested shutdown"
stop_owned vite term 1
'''
    rc, expired, _ = run("already-dead server clean exit", ["bash", "-c", early], scratch, timeout=3, env=env)
    assert rc == 0 and not expired
