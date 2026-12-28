"""restart-blob-door.sh against stub systemctl and curl."""
import os
import pathlib
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).with_name('restart-blob-door.sh')
# The stubs treat the binary's text as its behaviour: "good", "bad" or "slow".
SYSTEMCTL = '''#!/bin/bash
echo "$*" >> "$STATE/calls"
[[ "$1" == restart ]] && echo 0 > "$STATE/polls"
exit 0
'''
CURL = '''#!/bin/bash
n=$(($(cat "$STATE/polls") + 1)); echo $n > "$STATE/polls"
case "$(cat "$STATE/bin/door")" in
    good) exit 0 ;;
    slow) [[ $n -ge 3 ]] ;;
    *) exit 7 ;;
esac
'''


class RestartTest(unittest.TestCase):
    def run_script(self, new, previous):
        root = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory()))
        for d in ('bin', 'stubs'):
            (root / d).mkdir()
        (root / 'bin/door').write_text(new)
        if previous:
            (root / 'bin/door.previous').write_text(previous)
        for name, text in (('systemctl', SYSTEMCTL), ('curl', CURL), ('sleep', '#!/bin/bash\n')):
            stub = root / 'stubs' / name
            stub.write_text(text)
            stub.chmod(0o755)
        env = {**os.environ, 'STATE': str(root), 'BLOB_DOOR_START_WAIT': '5',
               'PATH': f"{root}/stubs:{os.environ['PATH']}"}
        done = subprocess.run(['bash', SCRIPT, root / 'bin/door', 'http://door/health'],
                              env=env, capture_output=True, text=True)
        restarts = (root / 'calls').read_text().count('restart ')
        return done, (root / 'bin/door').read_text(), restarts

    def test_slow_start_is_healthy(self):
        done, binary, restarts = self.run_script('slow', 'good')
        self.assertEqual((done.returncode, binary, restarts), (0, 'slow', 1), done.stderr)

    def test_unhealthy_binary_is_rolled_back_and_reported(self):
        done, binary, restarts = self.run_script('bad', 'good')
        self.assertEqual((done.returncode, binary, restarts), (1, 'good', 2), done.stderr)
        self.assertIn('restored the previous', done.stderr)

    def test_both_bad(self):
        done, _, _ = self.run_script('bad', 'bad')
        self.assertEqual(done.returncode, 1)
        self.assertIn('not healthy either', done.stderr)

    def test_first_install_has_nothing_to_restore(self):
        done, binary, restarts = self.run_script('bad', None)
        self.assertEqual((done.returncode, binary, restarts), (1, 'bad', 1))


if __name__ == '__main__':
    unittest.main()
