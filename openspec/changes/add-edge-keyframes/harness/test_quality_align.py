#!/usr/bin/env python3
"""Denominator and truncation checks for the quality scorer."""

import unittest

from quality import align_pairs, frame_count


def frame(width, height, mark):
    data = bytearray(width * height)
    start = 40 * width + 40
    data[start : start + 8] = bytes([mark]) * 8
    return bytes(data) + bytes(width * height // 2)


class Denominator(unittest.TestCase):
    def test_coverage_denominator_is_decoded_source_length(self):
        source = [frame(320, 120, n) for n in (1, 2, 3, 4)]
        decoded = [frame(320, 120, 2), frame(320, 120, 2)]
        pairs, ambiguous, duplicates = align_pairs(source, decoded, 320, 120)
        unique = len({index for index, _ in pairs})
        self.assertEqual(len(source), 4)
        self.assertEqual(unique, 1)
        self.assertEqual(duplicates, [(1, 1)])
        self.assertEqual(ambiguous, [])
        self.assertNotEqual(len(pairs), len(source))

    def test_partial_frame_is_not_dropped(self):
        with self.assertRaises(SystemExit):
            frame_count(100, 40)

    def test_exact_multiple_counts_every_frame(self):
        self.assertEqual(frame_count(240, 80), 3)


if __name__ == "__main__":
    unittest.main()
