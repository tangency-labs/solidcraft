#!/usr/bin/env python3
"""Compare archived sampling runs without treating faster but dirtier as a win.

The manifest contains { "pairs": [{ "case": "...", "seed": 123,
"reference": "ref.exr", "baseline": "a.exr", "candidate": "b.exr",
"wall": [{"baseline_s": 0.6, "candidate_s": 0.7}, ...] }, ...] }.
Wall pairs must be same machine, scene and seed; exclude cold runs explicitly.
The reference needs independently established capture provenance; distinct
file digests are necessary, not sufficient, for independent evidence.
"""
import argparse
import json
import math
from pathlib import Path
from statistics import median

import numpy as np

from check_denoise_quality import compare_metadata, digest, read, rms


def compare(manifest):
    with manifest.open("rb") as f:
        content = f.read((1 << 20) + 1)
    if len(content) > 1 << 20:
        raise ValueError("sampling manifest exceeds 1 MiB")
    pairs = json.loads(content)["pairs"]
    if type(pairs) is not list or not 1 <= len(pairs) <= 64:
        raise ValueError("expected 1 to 64 paired cases")
    seen = set()
    rows = []
    for pair in pairs:
        key = pair["case"], pair["seed"]
        if (type(key[0]) is not str or not key[0] or type(key[1]) is not int or
                not 0 <= key[1] < 2**32 or key in seen):
            raise ValueError("invalid or duplicate case and seed")
        seen.add(key)
        paths = tuple((manifest.parent / pair[tag]).resolve()
                      for tag in ("baseline", "candidate", "reference"))
        pins = tuple(map(digest, paths))
        if pins[2] in pins[:2] or len(set(paths)) != 3:
            raise ValueError("independent reference and three files required")
        inputs = [read(p) for p in paths]
        if pins != tuple(map(digest, paths)):
            raise ValueError("inputs changed during measurement")
        ref = inputs[2]
        for x in inputs:
            if x[2:4] != ref[2:4]:
                raise ValueError("image windows differ")
            compare_metadata(ref[4], x[4])
        # Include black background to catch new leaks/geometry and score
        # partial-coverage alpha independently, on the same reference mask.
        full = np.ones(ref[1].shape, dtype=bool)
        edge = (0 < ref[1]) & (ref[1] < 1)
        if not edge.any():
            raise ValueError("reference does not contain partial coverage")
        quality = [(rms(x[0], ref[0], full),
                    float(np.sqrt(np.mean((x[1][edge] - ref[1][edge])**2, dtype=np.float64))))
                   for x in inputs[:2]]
        wall = pair["wall"]
        if type(wall) is not list or not 1 <= len(wall) <= 16:
            raise ValueError("expected 1 to 16 warm wall-time pairs")
        ratios = []
        for record in wall:
            a, b = record["baseline_s"], record["candidate_s"]
            if any(type(t) not in (int, float) or not math.isfinite(t) or t <= 0 for t in (a, b)):
                raise ValueError("wall times must be finite and positive")
            ratio = b / a
            if not math.isfinite(ratio) or ratio <= 0:
                raise ValueError("wall ratio is outside the numerical range")
            ratios.append(ratio)
        speed = median(ratios)
        baseline, candidate = quality
        rows.append({"wall_ratio": speed, "baseline_rgb_rmse": baseline[0],
                     "candidate_rgb_rmse": candidate[0], "baseline_edge_alpha_rmse": baseline[1],
                     "candidate_edge_alpha_rmse": candidate[1],
                     "candidate_dominates": speed <= 1 and all(b <= a for a, b in zip(baseline, candidate)) and
                         (speed < 1 or baseline != candidate),
                     "baseline_dominates": speed >= 1 and all(a <= b for a, b in zip(baseline, candidate)) and
                         (speed > 1 or baseline != candidate)})
    return {"pairs": len(rows), "rows": rows,
            "candidate_dominates": sum(x["candidate_dominates"] for x in rows),
            "baseline_dominates": sum(x["baseline_dominates"] for x in rows),
            "promotes_default": False}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manifest", type=Path)
    try:
        outcome = compare(parser.parse_args().manifest)
    except (OSError, ValueError, KeyError, TypeError, RuntimeError, OverflowError) as error:
        print(json.dumps({"input_error": str(error), "promotes_default": False}))
        return 2
    print(json.dumps(outcome, allow_nan=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
