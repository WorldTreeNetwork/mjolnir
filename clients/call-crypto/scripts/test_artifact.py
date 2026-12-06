# SPDX-License-Identifier: AGPL-3.0-or-later
"""Staging tests for scripts/artifact.py (C3 server review R2; review 47dd4bcc F2). ARTIFACT_DIR is
a produced artifact (scripts/produce-artifact.sh) and REPO the source tree it was built from; every
case works on a private copy of it. The caller's expected provenance digest is taken from the
ORIGINAL directory in setUp and held apart from the copy, as build-release.sh holds
MJOLNIR_CALL_ARTIFACT_SHA256 apart from MJOLNIR_CALL_ARTIFACT."""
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


def stage(art, dest, expect):
    return run("stage", art, dest, "--expect-provenance-sha256", expect, "--repo", os.environ["REPO"])


@unittest.skipUnless(SRC, "ARTIFACT_DIR not set")
class Stage(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.art = os.path.join(self.tmp, "art")
        shutil.copytree(SRC, self.art)
        self.prov = json.load(open(os.path.join(self.art, "provenance.json")))
        self.tar = os.path.join(self.art, self.prov["archive"]["name"])
        self.dest = os.path.join(self.tmp, "priv-call")
        self.expect = sha(open(os.path.join(SRC, "provenance.json"), "rb").read())

    def stage(self, expect=None):
        return stage(self.art, self.dest, expect or self.expect)

    def current_expect(self):
        """What a caller handed the ALTERED provenance would expect: the downstream checks must
        still refuse substituted bytes even then."""
        return sha(open(os.path.join(self.art, "provenance.json"), "rb").read())

    def reprov(self, mutate):
        """Rewrite provenance through `mutate(dict)` and resum; the expectation follows it, so the
        provenance VALIDATION (not the digest) is what must refuse."""
        mutate(self.prov)
        self.resum()
        r = self.stage(self.current_expect())
        self.assertNotEqual(r.returncode, 0, r.stdout)
        self.assertFalse(os.path.lexists(self.dest))
        return r.stderr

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
        r = self.stage()
        self.assertNotEqual(r.returncode, 0, why)
        self.assertFalse(os.path.lexists(self.dest), why)
        self.assertFalse([n for n in os.listdir(self.tmp) if "staging" in n], why)
        return r

    def test_good_artifact_stages_and_passes_the_release_check(self):
        r = self.stage()
        self.assertEqual(r.returncode, 0, r.stderr)
        for root, dirs, files in os.walk(self.dest):
            for n in [root] + [os.path.join(root, f) for f in files]:
                self.assertEqual(os.lstat(n).st_mode & 0o077, 0, n)
        c = subprocess.run([sys.executable, CHECK, self.dest, "--repo", os.environ["REPO"], "--require"], capture_output=True, text=True)
        self.assertEqual(c.returncode, 0, c.stdout + c.stderr)

    def test_existing_destination_refused(self):
        os.mkdir(self.dest)
        r = self.stage()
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
        # Even a caller handed this provenance digest: staging accepts the archive (its manifest
        # still matches provenance) but the release check refuses the changed bytes.
        r = self.stage(self.current_expect())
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
        r = self.stage(self.current_expect())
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

    # ---- review 47dd4bcc F2: the caller's expected digest and strict provenance ----

    def test_missing_expectation_refused(self):
        r = run("stage", self.art, self.dest)
        self.assertNotEqual(r.returncode, 0)
        r = stage(self.art, self.dest, "")
        self.assertNotEqual(r.returncode, 0)
        self.assertFalse(os.path.lexists(self.dest))

    def test_wrong_expectation_refused(self):
        r = self.stage("f" * 64)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("expected", r.stderr)

    def test_resummed_valid_looking_provenance_refused_against_the_original_digest(self):
        self.prov["mjolnir"]["rev"] = "1" * 40
        self.resum()
        r = self.refused("re-written provenance, directory sums consistent")
        self.assertIn("expected", r.stderr)

    def test_recorded_unpinned_refused(self):
        self.assertIn("recorded-unpinned", self.reprov(lambda p: p["install"].__setitem__("tree", "recorded-unpinned")))

    def test_each_pin_refused(self):
        cases = {
            "moq pin": lambda p: p["moq"].__setitem__("pin", "0" * 40),
            "bun.lock": lambda p: p["moq"].__setitem__("bun_lock_sha256", "0" * 64),
            "bun version": lambda p: p["tools"]["bun"].__setitem__("version", "1.4.3"),
            "bun zip": lambda p: p["tools"]["bun"].__setitem__("zip_sha256", "0" * 64),
            "bun binary": lambda p: p["tools"]["bun"].__setitem__("binary_sha256", "0" * 64),
            "node version": lambda p: p["tools"]["node"].__setitem__("version", "v26.2.0"),
            "node binary": lambda p: p["tools"]["node"].__setitem__("binary_sha256", "0" * 64),
            "tree": lambda p: p["install"].__setitem__("node_modules_manifest_sha256", "0" * 64),
            "unpinned platform": lambda p: p["tools"]["bun"].__setitem__("platform", "linux-x64"),
            "null rev": lambda p: p["mjolnir"].__setitem__("rev", "0" * 40),
            "short tree": lambda p: p["mjolnir"].__setitem__("tree", "abc"),
            "sources": lambda p: p["mjolnir"].__setitem__("sources_sha256", "0" * 64),
            "extra key": lambda p: p.__setitem__("note", "x"),
            "missing key": lambda p: p["tools"].pop("node"),
            "extra tool key": lambda p: p["tools"]["node"].__setitem__("path", "/x"),
            "schema id": lambda p: p.__setitem__("schema", "mjolnir-call-artifact/2"),
        }
        for label, mut in cases.items():
            with self.subTest(pin=label):
                self.prov = json.load(open(os.path.join(SRC, "provenance.json")))
                self.reprov(mut)

    def test_review_probe_relabelled_old_page_refused(self):
        """Review 47dd4bcc probe.py, synthetic: zero rev/tree, wrong moq/lock/node and
        recorded-unpinned install, local sums recomputed; even with its own digest expected."""
        self.reprov(lambda p: (p["mjolnir"].update(rev="0" * 40, tree="0" * 40),
                               p["moq"].update(pin="wrong", bun_lock_sha256="wrong"),
                               p["tools"]["node"].update(version="wrong", binary_sha256="wrong"),
                               p["install"].__setitem__("tree", "recorded-unpinned")))

    def test_provenance_symlink_refused(self):
        p = os.path.join(self.art, "provenance.json")
        real = os.path.join(self.tmp, "prov-real.json")
        os.rename(p, real)
        os.symlink(real, p)
        self.refused("provenance symlink")

    def test_symlinked_destination_parent_refused(self):
        os.mkdir(os.path.join(self.tmp, "real"))
        os.symlink(os.path.join(self.tmp, "real"), os.path.join(self.tmp, "link"))
        r = stage(self.art, os.path.join(self.tmp, "link", "call"), self.expect)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(os.listdir(os.path.join(self.tmp, "real")), [])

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
