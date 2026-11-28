#!/usr/bin/env python3
"""PSNR and SSIM of a harness IVF/H264 capture against the source y4m.

Alignment is the burned-in frame counter. Each decoded frame is matched to the
source frame whose counter crop is closest, then the full frames are scored.
A frame that does not match a unique source counter is reported and dropped.
"""

import argparse
import subprocess
import sys
from pathlib import Path


def run(cmd):
    subprocess.run(cmd, check=True)


def decode_y4m(src: Path, dest: Path, width: int, height: int):
    run(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            str(src),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            str(dest),
        ]
    )


def decode_capture(src: Path, dest: Path):
    run(
        [
            "ffmpeg",
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            str(src),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            str(dest),
        ]
    )


def frames(path: Path, size: int):
    data = path.read_bytes()
    if len(data) % size:
        raise SystemExit(f"{path} size {len(data)} is not a multiple of {size}")
    return [data[i : i + size] for i in range(0, len(data), size)]


def crop(frame: bytes, width: int, height: int):
    # drawtext sits at x=40,y=40,fontsize=48. Take the luma rectangle.
    x, y, w, h = 40, 40, 220, 64
    rows = []
    for row in range(y, y + h):
        start = row * width + x
        rows.append(frame[start : start + w])
    return b"".join(rows)


def mse(a: bytes, b: bytes) -> float:
    return sum((x - y) * (x - y) for x, y in zip(a, b)) / len(a)


def align_pairs(source, decoded, width, height, minimum):
    """Match each decoded frame to one source frame by the counter crop.

    Returns (pairs, ambiguous). A pair is (source_index, decoded_frame).
    A second-best crop within 5% of the best is ambiguous and dropped.
    """
    templates = [crop(frame, width, height) for frame in source]
    pairs = []
    ambiguous = 0
    for frame in decoded:
        sample = crop(frame, width, height)
        ranked = sorted((mse(sample, template), index) for index, template in enumerate(templates))
        best, second = ranked[0], ranked[1] if len(ranked) > 1 else (best[0] + 1, None)
        if second[1] is not None and best[0] > 0 and second[0] < best[0] * 1.05:
            ambiguous += 1
            continue
        if second[1] is not None and best[0] == 0 and second[0] == 0:
            ambiguous += 1
            continue
        pairs.append((best[1], frame))
    return pairs, ambiguous, len(pairs) >= minimum


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--y4m", type=Path, required=True)
    parser.add_argument("--capture", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    args = parser.parse_args()
    width, height = 1280, 720
    size = width * height * 3 // 2
    args.work.mkdir(parents=True, exist_ok=True)
    source_raw = args.work / "source.yuv"
    capture_raw = args.work / "capture.yuv"
    decode_y4m(args.y4m, source_raw, width, height)
    decode_capture(args.capture, capture_raw)
    source = frames(source_raw, size)
    decoded = frames(capture_raw, size)
    if not source or not decoded:
        print("quality_difference=missing reason=no-frames")
        return 2
    pairs, ambiguous, enough = align_pairs(source, decoded, width, height, 10)
    if not enough:
        print(
            f"quality_difference=missing reason=alignment frames_scored={len(pairs)} ambiguous={ambiguous} decoded={len(decoded)}"
        )
        return 2
    ref = args.work / "aligned-ref.yuv"
    got = args.work / "aligned-got.yuv"
    ref.write_bytes(b"".join(source[index] for index, _ in pairs))
    got.write_bytes(b"".join(frame for _, frame in pairs))
    text, code, count = score(ref, got)
    print(text)
    print(
        f"aligned_frames={count} ambiguous={ambiguous} decoded={len(decoded)} source={len(source)} ffmpeg_status={code}"
    )
    return 0


def score(reference: Path, decoded: Path):
    proc = subprocess.run(
        [
            "ffmpeg",
            "-hide_banner",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            "-s",
            "1280x720",
            "-i",
            str(reference),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            "-s",
            "1280x720",
            "-i",
            str(decoded),
            "-filter_complex",
            "[0:v][1:v]psnr;[0:v][1:v]ssim",
            "-f",
            "null",
            "-",
        ],
        capture_output=True,
        text=True,
    )
    lines = [
        line
        for line in proc.stderr.splitlines()
        if "PSNR" in line or "SSIM" in line or "Parsed_psnr" in line or "Parsed_ssim" in line
    ]
    count = len(frames(decoded, 1280 * 720 * 3 // 2))
    return "\n".join(lines) if lines else proc.stderr[-500:], proc.returncode, count


if __name__ == "__main__":
    sys.exit(main())
