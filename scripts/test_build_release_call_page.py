#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""build-release.sh call-page staging (C3 server review R2; review 47dd4bcc F1/F2).

CallEnabledWithoutArtifact needs no artifact and never skips: the working-tree build-release.sh
runs in a minimal root with mise stubbed, and a call-enabled build without MJOLNIR_CALL_ARTIFACT
must stop before `mix compile` (F1); the off build still compiles.

ARTIFACT_DIR: an artifact produced by clients/call-crypto/scripts/produce-artifact.sh from
ARTIFACT_REV (a commit). Each case runs the REAL build-release.sh in a fresh release root made by
`git archive ARTIFACT_REV`, with mise/build helpers stubbed; the stub records whether a staged,
manifest-bearing priv/call existed when `mix compile` ran. The release scripts themselves
(build-release.sh, release_control.py, artifact.py: none is a page source) are the working tree's.
The stub's `mix release` packages priv the way the real one does, so the seal that follows it
(call delivery review 2026-12-26, findings 4 and 6) checks a real packaged copy.
"""
import hashlib
import json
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
    if os.environ.get('STUB_TOUCH_DURING_COMPILE') and os.path.exists('priv/call/index.html'):
        os.chmod('priv/call/index.html', 0o644)
with open(os.environ['BUILD_CALLS'],'a') as f: f.write(line+'\n')
if 'hex.audit' in args:
    with open('.release-audit.json','w') as f: json.dump({'runs':[{'results':[]}]},f)
if 'release' in args:
    import shutil
    packaged='_build/prod/rel/mjolnir/lib/mjolnir-0.1.0/priv'
    os.makedirs(packaged)
    if os.path.isdir('priv/call'):
        shutil.copytree('priv/call', packaged+'/call')
        mode=os.environ.get('STUB_PACKAGING','')
        if mode=='other-page':
            with open(packaged+'/call/index.html','a') as f: f.write('<!-- not the verified page -->')
        if mode=='extra-file':
            with open(packaged+'/call/extra.js','w') as f: f.write('1')
        if mode=='touch-source':
            os.chmod('priv/call/index.html', 0o644)
'''


SIGNALS = ["MJOLNIR_CALL_ARTIFACT", "MJOLNIR_CALL_ARTIFACT_SHA256", "MJOLNIR_CALL_ORIGIN",
           "MJOLNIR_CALL_TLS_INGRESS_SOCKET", "MJOLNIR_REQUIRE_CALL_PAGE"]


class CallEnabledWithoutArtifact(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.root = self.tmp / "root"
        (self.root / "priv").mkdir(parents=True)
        (self.root / "scripts").mkdir()
        shutil.copy(REPO / "scripts" / "build-release.sh", self.root / "scripts" / "build-release.sh")
        (self.root / "scripts" / "build-reflect-quic.sh").write_text("exit 0\n")
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        (self.bin / "mise").write_text(STUB)
        (self.bin / "mise").chmod(0o755)
        self.calls = self.tmp / "calls"
        self.calls.touch()

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def build(self, **extra):
        env = dict(os.environ, PATH=f"{self.bin}{os.pathsep}{os.environ['PATH']}",
                   BUILD_CALLS=str(self.calls), MJOLNIR_BUILD_CACHE=str(self.tmp / "cache"))
        for k in SIGNALS:
            env.pop(k, None)
        env.update(extra)
        return subprocess.run(["bash", str(self.root / "scripts" / "build-release.sh"), str(self.root), "t"],
                              env=env, capture_output=True, text=True, timeout=60)

    def compiled(self):
        return [l for l in self.calls.read_text().splitlines() if "mix compile" in l]

    def test_off_still_compiles_without_a_page(self):
        r = self.build()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("embeds no call page", r.stdout)
        self.assertEqual(self.compiled(), ["exec -- mix compile --force [priv/call/manifest.json=False]"])

    def test_off_spellings_still_compile(self):
        for extra in ({"MJOLNIR_CALL_ORIGIN": ""}, {"MJOLNIR_CALL_TLS_INGRESS_SOCKET": ""},
                      {"MJOLNIR_REQUIRE_CALL_PAGE": ""}, {"MJOLNIR_REQUIRE_CALL_PAGE": "0"}):
            with self.subTest(extra=extra):
                self.calls.write_text("")
                r = self.build(**extra)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(len(self.compiled()), 1)

    def test_enabled_without_artifact_refused_before_compile(self):
        for k, v in [("MJOLNIR_CALL_ORIGIN", "https://call.example.test"),
                     ("MJOLNIR_CALL_TLS_INGRESS_SOCKET", "/run/mjolnir-call/page.sock"),
                     ("MJOLNIR_REQUIRE_CALL_PAGE", "1")]:
            with self.subTest(signal=k):
                self.calls.write_text("")
                r = self.build(**{k: v})
                self.assertNotEqual(r.returncode, 0, r.stdout)
                self.assertIn(f"{k} is set", r.stderr)
                self.assertEqual(self.compiled(), [])

    def test_artifact_without_expected_digest_refused_before_compile(self):
        r = self.build(MJOLNIR_CALL_ARTIFACT=str(self.tmp / "art"))
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("MJOLNIR_CALL_ARTIFACT_SHA256", r.stderr)
        self.assertEqual(self.compiled(), [])


@unittest.skipUnless(ART and REV, "ARTIFACT_DIR/ARTIFACT_REV not set")
class BuildReleaseCallPage(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.root = self.tmp / "root"
        self.root.mkdir()
        tar = subprocess.run(["git", "-C", str(REPO), "archive", REV], capture_output=True, check=True).stdout
        subprocess.run(["tar", "-x", "-C", str(self.root)], input=tar, check=True)
        for script in ["scripts/build-release.sh", "scripts/release_control.py", "clients/call-crypto/scripts/artifact.py"]:
            shutil.copy(REPO / script, self.root / script)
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
        # The release caller's expectation, held apart from the copied directory (F2).
        self.expect = hashlib.sha256((Path(ART) / "provenance.json").read_bytes()).hexdigest()

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def build(self, artifact, expect=None, **extra):
        env = dict(os.environ, PATH=f"{self.bin}{os.pathsep}{os.environ['PATH']}",
                   BUILD_CALLS=str(self.calls), MJOLNIR_BUILD_CACHE=str(self.tmp / "cache"))
        for k in SIGNALS:
            env.pop(k, None)
        if artifact:
            env["MJOLNIR_CALL_ARTIFACT"] = str(artifact)
            env["MJOLNIR_CALL_ARTIFACT_SHA256"] = expect or self.expect
        env.update(extra)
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

    def test_release_is_sealed_with_the_verified_page(self):
        r = self.build(self.art)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        provenance = json.loads((Path(ART) / "provenance.json").read_text())
        record = json.loads((self.root / ".call-page.json").read_text())
        self.assertEqual(record["schema"], "mjolnir-call-page-record/1")
        self.assertEqual(record["build_id"], provenance["page"]["build_id"])
        self.assertEqual(record["manifest_sha256"], provenance["page"]["manifest_sha256"])
        self.assertEqual(record["provenance_sha256"], self.expect)
        self.assertEqual(record["archive_sha256"], provenance["archive"]["sha256"])
        packaged = self.root / "_build/prod/rel/mjolnir/lib/mjolnir-0.1.0/priv/call"
        self.assertEqual(record["files"], sum(1 for p in packaged.rglob("*") if p.is_file()))
        self.assertEqual(hashlib.sha256((packaged / "manifest.json").read_bytes()).hexdigest(), record["manifest_sha256"])
        self.assertFalse((self.root / ".call-page.stage.json").exists())
        self.assertIn("call page record: build " + record["build_id"], r.stdout)

    def test_packaged_page_that_is_not_the_verified_page_is_refused(self):
        for mode, message in [("other-page", "not the verified page"), ("extra-file", "not the verified page"),
                              ("touch-source", "changed during packaging")]:
            with self.subTest(mode=mode):
                r = self.build(self.art, STUB_PACKAGING=mode)
                self.assertNotEqual(r.returncode, 0, r.stdout)
                self.assertIn(message, r.stderr)
                self.assertFalse((self.root / ".call-page.json").exists())

    def test_page_free_build_never_carries_a_record(self):
        (self.root / ".call-page.json").write_text('{"left": "by an earlier build of this tree"}')
        (self.root / ".call-page.stage.json").write_text("{}")
        r = self.build(None)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse((self.root / ".call-page.json").exists())
        self.assertFalse((self.root / ".call-page.stage.json").exists())

    def test_build_tree_is_taken_from_the_sender_before_the_page_is_staged(self):
        # rsync -a keeps the sender's modes. Nothing group/other writable survives to the compile.
        loose = self.root / "lib" / "mjolnir" / "call_page.ex"
        loose.chmod(0o666)
        (self.root / "lib").chmod(0o777)
        r = self.build(self.art)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual((loose.stat().st_mode & 0o022, (self.root / "lib").stat().st_mode & 0o022), (0, 0))

    def test_build_tree_whose_parent_others_can_write_is_refused_before_compile(self):
        self.tmp.chmod(0o777)
        try:
            r = self.build(self.art)
        finally:
            self.tmp.chmod(0o700)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("owned by the builder, not group/other writable", r.stderr)
        self.assertEqual(self.compiled(), [])
        self.assertFalse((self.root / "priv" / "call").exists())

    def test_staged_page_is_private(self):
        r = self.build(self.art)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for p in [self.root / "priv" / "call", *(self.root / "priv" / "call").rglob("*")]:
            self.assertEqual(p.stat().st_mode & 0o077, 0, p)

    def test_wrong_expected_digest_refused_before_compile(self):
        r = self.build(self.art, expect="0" * 64)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("expected", r.stderr)
        self.assertEqual(self.compiled(), [])
        self.assertFalse((self.root / "priv" / "call").exists())

    def test_resummed_provenance_refused_against_the_callers_digest(self):
        p = self.art / "provenance.json"
        p.write_bytes(p.read_bytes().replace(b'"pinned"', b'"recorded-unpinned"'))
        sums = self.art / "SHA256SUMS"
        lines = [l for l in sums.read_text().splitlines() if not l.endswith("  provenance.json")]
        sums.write_text("\n".join(lines + [hashlib.sha256(p.read_bytes()).hexdigest() + "  provenance.json"]) + "\n")
        r = self.build(self.art)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(self.compiled(), [])

    def test_staged_tree_changed_during_compile_refused(self):
        r = self.build(self.art, STUB_TOUCH_DURING_COMPILE="1")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("changed during compile", r.stderr)
        self.assertEqual(len(self.compiled()), 1)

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
        # Refused at stage (provenance sources != release tree, 47dd4bcc F2) before check-page's STALE.
        self.assertRegex(r.stdout + r.stderr, r"STALE|provenance sources \w+ are not the release tree's sources")
        self.assertEqual(self.compiled(), [])


if __name__ == "__main__":
    unittest.main()
