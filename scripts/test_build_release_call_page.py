#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""build-release.sh call-page staging (C3 server review R2).

ARTIFACT_DIR: an artifact produced by clients/call-crypto/scripts/produce-artifact.sh from
ARTIFACT_REV (a commit). Each case runs the REAL build-release.sh in a fresh release root made by
`git archive ARTIFACT_REV`, with mise/build helpers stubbed; the stub records whether a staged,
manifest-bearing priv/call existed when `mix compile` ran.
"""
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
ART = os.environ.get("ARTIFACT_DIR")
REV = os.environ.get("ARTIFACT_REV")

STUB = r'''#!/usr/bin/env python3
import json,os,sys
args=sys.argv[1:]
line=' '.join(args)
if 'compile' in args:
    line+=' [priv/call/manifest.json=%s]' % os.path.exists('priv/call/manifest.json')
with open(os.environ['BUILD_CALLS'],'a') as f: f.write(line+'\n')
if 'hex.audit' in args:
    with open('.release-audit.json','w') as f: json.dump({'runs':[{'results':[]}]},f)
'''


@unittest.skipUnless(ART and REV, "ARTIFACT_DIR/ARTIFACT_REV not set")
class BuildReleaseCallPage(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.root = self.tmp / "root"
        self.root.mkdir()
        tar = subprocess.run(["git", "-C", str(REPO), "archive", REV], capture_output=True, check=True).stdout
        subprocess.run(["tar", "-x", "-C", str(self.root)], input=tar, check=True)
        (self.root / ".mise.toml").touch()
        (self.root / "priv").mkdir(exist_ok=True)
        (self.root / "scripts" / "build-reflect-quic.sh").write_text("#!/bin/sh\nexit 0\n")
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        (self.bin / "mise").write_text(STUB)
        (self.bin / "mise").chmod(0o755)
        self.calls = self.tmp / "calls"
        self.calls.touch()
        self.art = self.tmp / "art"
        shutil.copytree(ART, self.art)

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def build(self, artifact):
        env = dict(os.environ, PATH=f"{self.bin}{os.pathsep}{os.environ['PATH']}",
                   BUILD_CALLS=str(self.calls), MJOLNIR_BUILD_CACHE=str(self.tmp / "cache"))
        env.pop("MJOLNIR_CALL_ARTIFACT", None)
        if artifact:
            env["MJOLNIR_CALL_ARTIFACT"] = str(artifact)
        return subprocess.run(["bash", str(self.root / "scripts" / "build-release.sh"), str(self.root), "t"],
                              env=env, capture_output=True, text=True)

    def compiled(self):
        return [l for l in self.calls.read_text().splitlines() if l.startswith("exec -- mix compile")]

    def test_no_artifact_removes_leftover_page_and_embeds_nothing(self):
        leftover = self.root / "priv" / "call"
        leftover.mkdir()
        (leftover / "manifest.json").write_text("{}")
        r = self.build(None)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("embeds no call page", r.stdout)
        self.assertEqual(self.compiled(), ["exec -- mix compile --force [priv/call/manifest.json=False]"])

    def test_good_artifact_is_staged_before_compile(self):
        r = self.build(self.art)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("check-page: OK", r.stdout)
        self.assertEqual(self.compiled(), ["exec -- mix compile --force [priv/call/manifest.json=True]"])

    def test_tampered_artifact_refused_before_compile(self):
        tar = next(self.art.glob("call-page-*.tar"))
        b = bytearray(tar.read_bytes())
        b[4096] ^= 1
        tar.write_bytes(b)
        r = self.build(self.art)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(self.compiled(), [])
        self.assertFalse((self.root / "priv" / "call").exists())

    def test_missing_artifact_dir_refused_before_compile(self):
        r = self.build(self.tmp / "nope")
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(self.compiled(), [])

    def test_stale_artifact_refused_before_compile(self):
        app = self.root / "clients" / "call-crypto" / "page" / "app.ts"
        app.write_text(app.read_text() + "\n// changed after the artifact was built\n")
        r = self.build(self.art)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("STALE", r.stdout + r.stderr)
        self.assertEqual(self.compiled(), [])


if __name__ == "__main__":
    unittest.main()
