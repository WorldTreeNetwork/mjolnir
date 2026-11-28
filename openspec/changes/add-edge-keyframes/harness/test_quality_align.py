"""Alignment only. No PSNR/SSIM and no capture."""

import unittest

from quality import align_pairs


def frame(width, height, mark):
    luma = bytearray(width * height)
    # The counter crop is x=40,y=40,w=220,h=64. One byte in that rectangle is the mark.
    luma[40 * width + 40] = mark
    return bytes(luma) + bytes(width * height // 2)


class AlignTest(unittest.TestCase):
    def test_unique_marks_pair_and_a_tie_is_dropped(self):
        width, height = 320, 180
        source = [frame(width, height, mark) for mark in (1, 2, 2)]
        decoded = [frame(width, height, 2), frame(width, height, 1)]
        pairs, ambiguous, enough = align_pairs(source, decoded, width, height, 1)
        self.assertEqual([index for index, _ in pairs], [0])
        self.assertEqual(ambiguous, 1)
        self.assertTrue(enough)
        _pairs, ambiguous, enough = align_pairs(source, decoded[:1], width, height, 2)
        self.assertFalse(enough)
        self.assertEqual(ambiguous, 1)


if __name__ == "__main__":
    unittest.main()
