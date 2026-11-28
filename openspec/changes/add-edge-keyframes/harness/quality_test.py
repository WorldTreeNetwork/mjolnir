#!/usr/bin/env python3
"""Alignment and geometry checks. No ffmpeg."""

import unittest

from quality import align_pairs, require_geometry


def frame(width, height, mark):
    data = bytearray(width * height)
    start = 40 * width + 40
    data[start : start + 8] = bytes([mark]) * 8
    return bytes(data) + bytes(width * height // 2)


class Align(unittest.TestCase):
    def test_unique_source_drops_a_second_decoded_frame(self):
        source = [frame(320, 120, n) for n in (1, 2, 3)]
        decoded = [frame(320, 120, 2), frame(320, 120, 2), frame(320, 120, 1)]
        pairs, ambiguous, duplicates = align_pairs(source, decoded, 320, 120)
        self.assertEqual(pairs, [(1, 0), (0, 2)])
        self.assertEqual(ambiguous, [])
        self.assertEqual(duplicates, [(1, 1)])
        self.assertEqual(len({s for s, _ in pairs}), len(pairs))

    def test_exact_tie_is_ambiguous(self):
        source = [frame(320, 120, 7), frame(320, 120, 7)]
        decoded = [frame(320, 120, 7)]
        pairs, ambiguous, duplicates = align_pairs(source, decoded, 320, 120)
        self.assertEqual(pairs, [])
        self.assertEqual(ambiguous, [0])
        self.assertEqual(duplicates, [])

    def test_geometry_rejects_a_different_capture(self):
        with self.assertRaises(SystemExit):
            require_geometry({"width": 640, "height": 360, "codec": "vp8"}, 1280, 720, "capture")


if __name__ == "__main__":
    unittest.main()
