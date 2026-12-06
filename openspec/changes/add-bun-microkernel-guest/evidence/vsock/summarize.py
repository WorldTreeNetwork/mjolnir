"""Summarize paired boot costs with a percentile interval resampling balanced blocks."""
import json
from pathlib import Path
import random
from statistics import median
import sys

for name in sys.argv[1:]:
    rows = json.loads(Path(name).read_text())
    print(name, len(rows), "rounds")
    for base, candidate in [("ref", "ref2"), ("ref", "vsock"), ("ref", "blk"), ("blk", "vsock")]:
        deltas = [100 * (row[candidate] / row[base] - 1) for row in rows]
        blocks = [deltas[i:i+4] for i in range(0, len(rows), 4)]
        rng = random.Random(80)
        draws = sorted(median(x for b in rng.choices(blocks, k=len(blocks)) for x in b)
                       for _ in range(5000))
        print(f"{candidate} vs {base}: {median(deltas):+.2f}%, "
              f"95% block bootstrap [{draws[125]:+.2f}, {draws[4874]:+.2f}]%, "
              f"medians {median(r[candidate] for r in rows):.2f} / "
              f"{median(r[base] for r in rows):.2f} ms")
