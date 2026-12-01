#!/usr/bin/env python3
"""Run kernel-rig cases with Certify Geometry on and off and compare them (local, not CI).

    python3 scripts/dev/certify-off-compare.py <solidcraft-cli> <area-or-case-dir>... [--out DIR]

Each case under tests/kernel-cases/<area>/ (or each case directory given) runs twice through
`solidcraft-cli kernel-cases --json`: as the rig always runs it (every proof), and with
`--certify=off` (each case's design built as one with the setting off is, its bounds sampled).
Prints, per area, how many cases answer the same, and for each that does not, both statuses and
the first fields that differ, with the wall time of each run. The rig itself always certifies.
"""

import json
import os
import subprocess
import sys
import time

SKIP = {"seconds", "ms", "elapsed_ms", "timings"}


def strip(o):
    if isinstance(o, dict):
        return {k: strip(v) for k, v in o.items() if k not in SKIP}
    if isinstance(o, list):
        return [strip(v) for v in o]
    return o


def diffs(a, b, path="", out=None):
    out = [] if out is None else out
    if len(out) >= 4:
        return out
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            diffs(a.get(k), b.get(k), f"{path}.{k}", out)
    elif isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for i, (x, y) in enumerate(zip(a, b)):
            diffs(x, y, f"{path}[{i}]", out)
    elif a != b:
        out.append(f"{path}: {str(a)[:60]} | {str(b)[:60]}")
    return out


def run(cli, case, certify):
    args = [cli, "kernel-cases", "--json", case] + ([] if certify else ["--certify=off"])
    start = time.monotonic()
    p = subprocess.run(args, capture_output=True, text=True, check=False)
    took = time.monotonic() - start
    try:
        return strip(json.loads(p.stdout)), took
    except json.JSONDecodeError:
        return {"unreadable": p.stdout[-200:], "stderr": p.stderr[-200:]}, took


def status(r):
    return ",".join(c.get("status", "?") for c in r) if isinstance(r, list) else "none"


def main():
    argv = sys.argv[1:]
    if len(argv) < 2:
        print(__doc__)
        return 2
    cli, targets = argv[0], argv[1:]
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "tests", "kernel-cases")
    for target in targets:
        cases = [target] if os.path.isfile(os.path.join(target, "recipe.json")) else sorted(
            os.path.join(root, target, c) for c in os.listdir(os.path.join(root, target))
            if os.path.isdir(os.path.join(root, target, c)))
        same, differ, time_on, time_off = 0, [], 0.0, 0.0
        for case in cases:
            on, t_on = run(cli, case, True)
            off, t_off = run(cli, case, False)
            time_on += t_on
            time_off += t_off
            if on == off:
                same += 1
            else:
                differ.append((os.path.basename(case), status(on), status(off), diffs(on, off)))
        print(f"{target}: {same} of {len(cases)} the same; on {time_on:.1f} s, off {time_off:.1f} s")
        for name, a, b, d in differ:
            print(f"  DIFF {name}  on={a} off={b}")
            for line in d:
                print(f"      {line}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
