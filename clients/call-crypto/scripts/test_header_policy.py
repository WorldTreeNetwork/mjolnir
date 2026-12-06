# SPDX-License-Identifier: AGPL-3.0-or-later
# C3 server/build review R6: check-page.py's header schema agrees with page/headers-vectors.json,
# the same vectors policy.mjs (page/policy.test.mjs) and call_page.ex (ExUnit) are checked against.
#   python3 -m unittest scripts/test_header_policy.py
import importlib.util
import json
import os
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("check_page", os.path.join(HERE, "check-page.py"))
check_page = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check_page)


class HeaderPolicy(unittest.TestCase):
    def test_vectors(self):
        with open(os.path.join(HERE, "..", "page", "headers-vectors.json")) as f:
            vectors = json.load(f)
        self.assertGreaterEqual(len(vectors), 30)
        for v in vectors:
            with self.subTest(v["name"]):
                self.assertEqual(check_page.header_policy(v["spec"]), v["want"])

    def test_shipped_policy(self):
        with open(os.path.join(HERE, "..", "page", "security-headers.json")) as f:
            self.assertEqual(check_page.header_policy(json.load(f)), "ok")


if __name__ == "__main__":
    unittest.main()
