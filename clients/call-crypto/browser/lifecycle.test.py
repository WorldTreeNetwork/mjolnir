#!/usr/bin/env python3
"""Real stalled TCP peer and owned child processes; no browser or relay."""
from pathlib import Path
import os
import signal
import socket
import subprocess
import tempfile
import threading
import time
import unittest

LIB = Path(__file__).with_name("lib.sh").resolve()


class Lifecycle(unittest.TestCase):
    def shell(self, body, timeout=7):
        with tempfile.TemporaryDirectory(prefix="c2-lifecycle-") as tmp:
            script = 'set -euo pipefail\nsource "$1"\nP="$2"\ntrap reap_owned EXIT\n' + body
            begin = time.monotonic()
            process = subprocess.Popen(["bash", "-c", script, "test", str(LIB), tmp],
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                       text=True, start_new_session=True)
            try:
                stdout, stderr = process.communicate(timeout=timeout)
                result = subprocess.CompletedProcess(process.args, process.returncode, stdout, stderr)
            finally:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                process.wait(timeout=2)
            self.assertLess(time.monotonic() - begin, timeout)
            return result

    def test_stalled_http_peer(self):
        listener = socket.socket()
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        listener.settimeout(.1)
        stop = threading.Event()
        connections = []
        def serve():
            while not stop.is_set():
                try:
                    conn, _ = listener.accept()
                    connections.append(conn)  # accept, never send a response
                except socket.timeout:
                    pass
        thread = threading.Thread(target=serve)
        thread.start()
        try:
            result = self.shell(f'sleep 60 & own vite $!\nwait_page vite http://127.0.0.1:{listener.getsockname()[1]}/ 2\n')
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertIn("did not serve", result.stderr)
        finally:
            stop.set()
            thread.join(timeout=1)
            listener.close()
            for conn in connections:
                conn.close()

    def test_deadline_reached_during_liveness_check_never_calls_curl(self):
        result = self.shell('''alive() { SECONDS=$((SECONDS + 2)); return 0; }
curl() { echo CURL_MUST_NOT_RUN >&2; return 97; }
wait_page vite http://unused.invalid/ 1
''')
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("did not serve", result.stderr)
        self.assertNotIn("CURL_MUST_NOT_RUN", result.stderr)

    def test_term_resistant_child_preserves_original_failure(self):
        result = self.shell('''python3 -c 'import signal,time,pathlib,sys; signal.signal(signal.SIGTERM,signal.SIG_IGN); pathlib.Path(sys.argv[1]).write_text("ready"); time.sleep(60)' "$P/ready" & own stubborn $!
wait_file stubborn "$P/ready" 2
exit 17
''')
        self.assertEqual(result.returncode, 17, result.stderr)

    def test_already_dead_server_zero_is_failure(self):
        result = self.shell('''bash -c 'while [ ! -e "$1" ]; do sleep 0.1; done; exit 0' child "$P/exit" & own vite $!
curl() { printf '%s\n' "$PAGE_NEEDLE"; }
wait_page vite http://mock.invalid/ 1
touch "$P/exit"
wait "$(pid_of vite)"
stop_owned vite term 1
''')
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("exited before requested teardown", result.stderr)


if __name__ == "__main__":
    unittest.main()
