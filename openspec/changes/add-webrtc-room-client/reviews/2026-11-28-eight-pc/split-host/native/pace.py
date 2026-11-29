#!/usr/bin/env python3
"""Pace a pre-encoded IVF at its own timestamps. Does not encode.

Seven processes share one file. Each logs wall-clock release time, the IVF
timestamp, and how late the release was. A file header of 30 fps is not the
measurement. This is native-ingress pacing, not a WHIP publisher.
"""
import os
import struct
import sys
import time

def load(path):
    rows = []
    with open(path, "rb") as fh:
        head = fh.read(32)
        if head[:4] != b"DKIF":
            raise SystemExit("not an IVF file")
        den, num = struct.unpack_from("<II", head, 16)
        if den <= 0 or num <= 0:
            raise SystemExit("bad IVF timebase")
        while True:
            prefix = fh.read(12)
            if len(prefix) < 12:
                break
            size, pts = struct.unpack("<IQ", prefix)
            payload = fh.read(size)
            if len(payload) != size:
                break
            rows.append((pts, payload))
    return den, num, rows

def main():
    path, name, seconds = sys.argv[1], sys.argv[2], float(sys.argv[3])
    den, num, sequence = load(path)
    scale = den / num
    if len(sequence) < 2:
        raise SystemExit("no frames")
    step = sequence[1][0] - sequence[0][0]
    if step <= 0:
        raise SystemExit("bad timestamp step")
    print(f"native-ingress {name} timebase={den}/{num}", flush=True)
    out = os.environ.get("PACE_OUT")
    sink = open(out, "wb") if out else None
    if sink:
        head = bytearray(open(path, "rb").read(32))
        struct.pack_into("<I", head, 24, 0)
        sink.write(head)
    start = time.monotonic()
    deadline = start + seconds
    index = 0
    late = 0
    released = 0
    print(f"native-ingress {name} frames={len(sequence)} step_pts={step}", flush=True)
    while True:
        pts, payload = sequence[index % len(sequence)]
        loop = index // len(sequence)
        media = (loop * (sequence[-1][0] + step) + pts) / scale
        target = start + media
        now = time.monotonic()
        if now < target:
            time.sleep(target - now)
            now = time.monotonic()
        if now >= deadline:
            break
        delay = now - target
        if delay > (step / scale) * 1.5:
            late += 1
        released += 1
        wall = time.time()
        print(f"{name} n={index} wall={wall:.6f} media={media:.6f} late_s={delay:.6f}", flush=True)
        if sink:
            sink.write(struct.pack("<IQ", len(payload), int(media * scale)))
            sink.write(payload)
        index += 1
    if sink:
        sink.close()
    span = time.monotonic() - start
    fps = released / span if span else 0
    print(f"native-ingress {name} released={released} span_s={span:.3f} fps={fps:.2f} late={late}", flush=True)

if __name__ == "__main__":
    main()
