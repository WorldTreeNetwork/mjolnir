#!/usr/bin/env python3
"""PSNR and SSIM of a harness IVF capture against the source y4m.

Alignment uses the burned-in counter crop. A decoded frame is kept only when
one source crop is strictly closer than the rest and that source index has
not already been used. Ambiguous crops and a second decoded frame for the
same source index are excluded. aligned/source is not coverage. Coverage is
the count of unique accepted source indices over the source length.
"""

import argparse
import json
import subprocess
import sys
from pathlib import Path


def probe_video(path: Path):
    proc = subprocess.run(
        [
            "ffprobe",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,width,height,nb_frames",
            "-of",
            "json",
            str(path),
        ],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise SystemExit(f"ffprobe {path} failed: {proc.stderr.strip()}")
    streams = json.loads(proc.stdout).get("streams") or []
    if not streams:
        raise SystemExit(f"{path} has no video stream")
    stream = streams[0]
    return {
        "codec": stream.get("codec_name"),
        "width": int(stream["width"]),
        "height": int(stream["height"]),
        "nb_frames": stream.get("nb_frames"),
    }


def require_geometry(probed, width, height, label):
    if probed["width"] != width or probed["height"] != height:
        raise SystemExit(
            f"geometry {label} {probed['width']}x{probed['height']} codec={probed['codec']} "
            f"expected {width}x{height}"
        )


def decode(src: Path, dest: Path):
    proc = subprocess.run(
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
        ],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise SystemExit(f"ffmpeg decode {src} failed {proc.returncode}: {proc.stderr[-400:]}")


def frame_count(nbytes: int, size: int):
    """Full frames only. A trailing partial frame is an error, not a dropped frame."""
    if size <= 0:
        raise SystemExit(f"frame byte size {size} is not positive")
    remainder = nbytes % size
    if remainder:
        raise SystemExit(
            f"decoded size {nbytes} is not a multiple of frame bytes {size} "
            f"(remainder {remainder}); partial frame not ignored"
        )
    return nbytes // size


def frames(path: Path, size: int):
    data = path.read_bytes()
    count = frame_count(len(data), size)
    return [data[i : i + size] for i in range(0, count * size, size)]


def crop(frame: bytes, width: int, height: int):
    # drawtext sits at x=40,y=40,fontsize=48. Take the luma rectangle.
    x, y, w, h = 40, 40, 220, 64
    if width < x + w or height < y + h:
        raise SystemExit(f"frame {width}x{height} is smaller than the counter crop")
    rows = []
    for row in range(y, y + h):
        start = row * width + x
        rows.append(frame[start : start + w])
    return b"".join(rows)


def mse(a: bytes, b: bytes) -> float:
    total = 0
    for x, y in zip(a, b, strict=True):
        diff = x - y
        total += diff * diff
    return total / len(a)


def rank_crops(sample: bytes, templates: list):
    """Best crop first. Equal scores keep the earlier source index."""
    try:
        import numpy as np
    except ImportError:
        np = None
    if np is not None and templates:
        table = np.stack([np.frombuffer(item, dtype=np.uint8) for item in templates]).astype(np.int32)
        got = np.frombuffer(sample, dtype=np.uint8).astype(np.int32)
        scores = ((table - got) ** 2).sum(axis=1) / table.shape[1]
        order = np.argsort(scores, kind="stable")
        return [(float(scores[index]), int(index)) for index in order]
    return sorted((mse(sample, template), index) for index, template in enumerate(templates))


def align_pairs(source, decoded, width, height):
    """Return accepted pairs, ambiguous decoded indexes, and duplicate pairs.

    A pair is (source_index, decoded_index). Each source index is accepted once.
    """
    templates = [crop(frame, width, height) for frame in source]
    pairs = []
    ambiguous = []
    duplicates = []
    used = set()
    for decoded_index, frame in enumerate(decoded):
        sample = crop(frame, width, height)
        ranked = rank_crops(sample, templates)
        best = ranked[0]
        second = ranked[1] if len(ranked) > 1 else None
        tied = second is not None and (
            (best[0] > 0 and second[0] < best[0] * 1.05) or (best[0] == 0 and second[0] == 0)
        )
        if tied:
            ambiguous.append(decoded_index)
            continue
        if best[1] in used:
            duplicates.append((decoded_index, best[1]))
            continue
        used.add(best[1])
        pairs.append((best[1], decoded_index))
    return pairs, ambiguous, duplicates


def score(reference: Path, decoded: Path, width: int, height: int):
    size = f"{width}x{height}"
    proc = subprocess.run(
        [
            "ffmpeg",
            "-hide_banner",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            "-s",
            size,
            "-i",
            str(reference),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "yuv420p",
            "-s",
            size,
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
    text = "\n".join(lines) if lines else proc.stderr[-500:]
    return text, proc.returncode


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--y4m", type=Path, required=True)
    parser.add_argument("--capture", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    parser.add_argument("--width", type=int, default=1280)
    parser.add_argument("--height", type=int, default=720)
    parser.add_argument("--minimum", type=int, default=10)
    args = parser.parse_args()
    width, height = args.width, args.height
    size = width * height * 3 // 2
    source_probe = probe_video(args.y4m)
    capture_probe = probe_video(args.capture)
    require_geometry(source_probe, width, height, "source")
    require_geometry(capture_probe, width, height, "capture")
    args.work.mkdir(parents=True, exist_ok=True)
    source_raw = args.work / "source.yuv"
    capture_raw = args.work / "capture.yuv"
    decode(args.y4m, source_raw)
    decode(args.capture, capture_raw)
    source_bytes = source_raw.stat().st_size
    capture_bytes = capture_raw.stat().st_size
    source = frames(source_raw, size)
    decoded = frames(capture_raw, size)
    print(
        f"decoded_bytes source={source_bytes} capture={capture_bytes} "
        f"frame_bytes={size} source_frames={len(source)} capture_frames={len(decoded)} "
        f"probe_nb_frames={capture_probe['nb_frames']}"
    )
    if not source or not decoded:
        print("quality_difference=missing reason=no-frames")
        return 2
    pairs, ambiguous, duplicates = align_pairs(source, decoded, width, height)
    unique_source = len({index for index, _ in pairs})
    print(
        "alignment "
        f"accepted={len(pairs)} unique_source={unique_source} "
        f"ambiguous={len(ambiguous)} duplicate_source={len(duplicates)} "
        f"decoded={len(decoded)} source={len(source)} "
        f"capture={capture_probe['width']}x{capture_probe['height']} codec={capture_probe['codec']} "
        f"nb_frames={capture_probe['nb_frames']}"
    )
    print(
        "coverage_unique_source="
        f"{unique_source}/{len(source)} "
        "note=unique accepted source indexes, not aligned/source"
    )
    mapping = args.work / "alignment.txt"
    mapping.write_text(
        "\n".join(f"source={src} decoded={dec}" for src, dec in pairs)
        + ("\n" if pairs else "")
        + "\n".join(f"ambiguous decoded={dec}" for dec in ambiguous)
        + ("\n" if ambiguous else "")
        + "\n".join(f"duplicate decoded={dec} source={src}" for dec, src in duplicates)
        + ("\n" if duplicates else "")
    )
    if len(pairs) < args.minimum or unique_source != len(pairs):
        print("quality_difference=missing reason=alignment")
        return 2
    by_source = {index: decoded[dec] for index, dec in pairs}
    ref = args.work / "aligned-ref.yuv"
    got = args.work / "aligned-got.yuv"
    order = [index for index, _ in pairs]
    ref.write_bytes(b"".join(source[index] for index in order))
    got.write_bytes(b"".join(by_source[index] for index in order))
    text, code = score(ref, got, width, height)
    print(text)
    print(f"ffmpeg_status={code} scored_pairs={len(pairs)} unique_source={unique_source}")
    return code


if __name__ == "__main__":
    sys.exit(main())
