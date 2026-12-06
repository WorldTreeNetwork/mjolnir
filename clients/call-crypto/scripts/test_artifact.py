# SPDX-License-Identifier: AGPL-3.0-or-later
"""Staging tests for scripts/artifact.py (C3 server review R2). ARTIFACT_DIR is a produced
artifact (scripts/produce-artifact.sh); every case works on a private copy of it."""
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(HERE, "artifact.py")
CHECK = os.path.join(HERE, "check-page.py")
SRC = os.environ.get("ARTIFACT_DIR")


def sha(b):
    return hashlib.sha256(b).hexdigest()


def run(*args):
    return subprocess.run([sys.executable, TOOL, *args], capture_output=True, text=True)


@unittest.skipUnless(SRC, "ARTIFACT_DIR not set")
class Stage(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.art = os.path.join(self.tmp, "art")
        shutil.copytree(SRC, self.art)
        self.prov = json.load(open(os.path.join(self.art, "provenance.json")))
        self.tar = os.path.join(self.art, self.prov["archive"]["name"])
        self.dest = os.path.join(self.tmp, "priv-call")

    def tearDown(self):
        shutil.rmtree(self.tmp)

    def resum(self):
        """Rewrite provenance + SHA256SUMS for the current archive (an attacker who controls the
        directory can do this; the staged manifest must still match the archive's contents)."""
        data = open(self.tar, "rb").read()
        self.prov["archive"]["sha256"], self.prov["archive"]["size"] = sha(data), len(data)
        pb = (json.dumps(self.prov, indent=1) + "\n").encode()
        open(os.path.join(self.art, "provenance.json"), "wb").write(pb)
        with open(os.path.join(self.art, "SHA256SUMS"), "w") as f:
            f.write(f"{sha(data)}  {self.prov['archive']['name']}\n{sha(pb)}  provenance.json\n")

    def rebuild(self, mutate):
        """Re-pack the archive's members through `mutate(list[(TarInfo, bytes)])`."""
        with tarfile.open(self.tar) as t:
            members = [(m, t.extractfile(m).read() if m.isfile() else b"") for m in t.getmembers()]
        members = mutate(members)
        with tarfile.open(self.tar, "w", format=tarfile.PAX_FORMAT) as t:
            for m, b in members:
                t.addfile(m, io.BytesIO(b) if m.isfile() else None)
        self.resum()

    def refused(self, why):
        r = run("stage", self.art, self.dest)
        self.assertNotEqual(r.returncode, 0, why)
        self.assertFalse(os.path.lexists(self.dest), why)
        self.assertFalse([n for n in os.listdir(self.tmp) if "staging" in n], why)
        return r

    def test_good_artifact_stages_and_passes_the_release_check(self):
        r = run("stage", self.art, self.dest)
        self.assertEqual(r.returncode, 0, r.stderr)
        c = subprocess.run([sys.executable, CHECK, self.dest, "--repo", os.environ["REPO"], "--require"], capture_output=True, text=True)
        self.assertEqual(c.returncode, 0, c.stdout + c.stderr)

    def test_existing_destination_refused(self):
        os.mkdir(self.dest)
        r = run("stage", self.art, self.dest)
        self.assertNotEqual(r.returncode, 0)

    def test_tampered_archive_byte(self):
        b = bytearray(open(self.tar, "rb").read())
        b[2000] ^= 1
        open(self.tar, "wb").write(b)
        self.refused("archive byte")

    def test_tampered_provenance(self):
        p = os.path.join(self.art, "provenance.json")
        open(p, "a").write(" ")
        self.refused("provenance")

    def test_missing_sums_entry(self):
        open(os.path.join(self.art, "SHA256SUMS"), "w").write("")
        self.refused("sums")

    def test_substituted_asset_with_resummed_archive(self):
        def mut(ms):
            out = []
            for m, b in ms:
                if m.isfile() and m.name.endswith("/index.js"):
                    b = b + b"\n//x"
                    m.size = len(b)
                out.append((m, b))
            return out

        self.rebuild(mut)
        # Staging accepts the archive (its manifest still matches provenance) but the release
        # check refuses the changed bytes against the manifest.
        r = run("stage", self.art, self.dest)
        self.assertEqual(r.returncode, 0, r.stderr)
        c = subprocess.run([sys.executable, CHECK, self.dest, "--repo", os.environ["REPO"], "--require"], capture_output=True, text=True)
        self.assertNotEqual(c.returncode, 0)

    def test_r3_probe_changed_asset_with_matching_manifest_entry_and_provenance(self):
        """Review R3 probe: change index.js, recompute its manifest size/sha256, keep build id and
        sources; the attacker also rewrites provenance and sums. Staging accepts it; the release
        check refuses because the build id is no longer the canonical id of the bytes."""
        new_manifest = {}

        def mut(ms):
            files = {m.name: b for m, b in ms if m.isfile()}
            man = json.loads(files["manifest.json"])
            out = []
            for m, b in ms:
                if m.isfile() and m.name.endswith("/index.js"):
                    b = b + b"\n//probe"
                    m.size = len(b)
                    for a in man["assets"]:
                        if a["name"] == "index.js":
                            a["sha256"], a["size"] = sha(b), len(b)
                out.append((m, b))
            mb = (json.dumps(man, indent=1) + "\n").encode()
            new_manifest["bytes"] = mb
            res = []
            for m, b in out:
                if m.name == "manifest.json":
                    b, m.size = mb, len(mb)
                res.append((m, b))
            return res

        self.rebuild(mut)
        self.prov["page"]["manifest_sha256"] = sha(new_manifest["bytes"])
        self.resum()
        r = run("stage", self.art, self.dest)
        self.assertEqual(r.returncode, 0, r.stderr)
        c = subprocess.run([sys.executable, CHECK, self.dest, "--repo", os.environ["REPO"], "--require"], capture_output=True, text=True)
        self.assertNotEqual(c.returncode, 0)
        self.assertIn("canonical", c.stdout + c.stderr)

    def test_substituted_manifest_with_resummed_archive(self):
        def mut(ms):
            out = []
            for m, b in ms:
                if m.name == "manifest.json":
                    b = b.replace(b'"schema"', b'"schema" ', 1)
                    m.size = len(b)
                out.append((m, b))
            return out

        self.rebuild(mut)
        self.refused("manifest vs provenance")

    def _member(self, name, kind=tarfile.REGTYPE, linkname=""):
        def mut(ms):
            m = tarfile.TarInfo(name)
            m.type, m.linkname = kind, linkname
            return ms + [(m, b"")]

        self.rebuild(mut)

    def test_symlink_member(self):
        self._member("assets/evil", tarfile.SYMTYPE, "/etc/passwd")
        self.refused("symlink")

    def test_hardlink_member(self):
        self._member("evil", tarfile.LNKTYPE, "index.html")
        self.refused("hardlink")

    def test_traversal_member(self):
        self._member("../evil")
        self.refused("traversal")

    def test_absolute_member(self):
        self._member("/tmp/evil")
        self.refused("absolute")

    def test_device_member(self):
        self._member("dev", tarfile.CHRTYPE)
        self.refused("device")

    def test_duplicate_member(self):
        self._member("index.html")
        self.refused("duplicate")


class Pack(unittest.TestCase):
    def test_deterministic_and_link_refusing(self):
        tmp = tempfile.mkdtemp()
        try:
            d = os.path.join(tmp, "p")
            os.makedirs(os.path.join(d, "assets", "b"))
            open(os.path.join(d, "index.html"), "w").write("x")
            open(os.path.join(d, "assets", "b", "a.js"), "w").write("y")
            a, b = os.path.join(tmp, "a.tar"), os.path.join(tmp, "b.tar")
            self.assertEqual(run("pack", d, a).returncode, 0)
            os.utime(os.path.join(d, "index.html"), (1, 1))
            self.assertEqual(run("pack", d, b).returncode, 0)
            self.assertEqual(open(a, "rb").read(), open(b, "rb").read())
            os.symlink("/etc/passwd", os.path.join(d, "l"))
            self.assertNotEqual(run("pack", d, os.path.join(tmp, "c.tar")).returncode, 0)
        finally:
            shutil.rmtree(tmp)


if __name__ == "__main__":
    unittest.main()
