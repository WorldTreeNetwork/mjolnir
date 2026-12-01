#!/usr/bin/env python3
import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('verify_tree', Path(__file__).with_name('verify-tree.py'))
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class VerifyTree(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        subprocess.run(['git', 'init', '-q', str(self.root)], check=True)
        (self.root / 'run.sh').write_text('echo test\n')
        (self.root / 'run.sh').chmod(0o755)
        (self.root / 'data').write_text('source\n')
        (self.root / 'link').symlink_to('data')
        (self.root / 'dangling').symlink_to('missing')
        subprocess.run(['git', '-C', str(self.root), 'add', '.'], check=True)
        self.tree = subprocess.check_output(['git', '-C', str(self.root), 'write-tree'], text=True).strip()
        self.dest = self.root / 'dest'
        self.dest.mkdir()
        archive = subprocess.Popen(['git', '-C', str(self.root), 'archive', self.tree], stdout=subprocess.PIPE)
        subprocess.run(['tar', '-xf', '-', '-C', str(self.dest)], stdin=archive.stdout, check=True)
        archive.stdout.close()
        self.assertEqual(archive.wait(), 0)

    def tearDown(self):
        self.temp.cleanup()

    def check(self):
        module.verify(self.root, self.tree, self.dest)

    def test_preserves_regular_executable_and_symlinks(self):
        self.check()

    def test_mode_change(self):
        (self.dest / 'run.sh').chmod(0o644)
        with self.assertRaisesRegex(ValueError, 'mode differs'):
            self.check()

    def test_extra_symlink(self):
        (self.dest / 'extra').symlink_to('data')
        with self.assertRaisesRegex(ValueError, 'unexpected entry'):
            self.check()

    def test_changed_symlink(self):
        (self.dest / 'link').unlink()
        (self.dest / 'link').symlink_to('missing')
        with self.assertRaisesRegex(ValueError, 'blob differs'):
            self.check()

    def test_file_replaced_by_link(self):
        (self.dest / 'data').unlink()
        (self.dest / 'data').symlink_to('../data')
        with self.assertRaisesRegex(ValueError, 'expected regular'):
            self.check()

    def test_changed_blob(self):
        (self.dest / 'data').write_text('changed\n')
        with self.assertRaisesRegex(ValueError, 'blob differs'):
            self.check()


if __name__ == '__main__':
    unittest.main()
