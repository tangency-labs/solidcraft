# SPDX-License-Identifier: MIT OR Apache-2.0
"""Paired control for scx's body check. Run directly with solidcraft-cli on PATH."""

import json
import math
import sys
from collections import defaultdict
from pathlib import Path
from statistics import mean

import scx

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python" / "bench"))
from run import check

# A regular 40-gon is 40 triangles with two 2.5 mm sides and an included angle of 2π/40.
HOLE_AREA = 40 * 2.5**2 * math.sin(math.tau / 40) / 2
PLATE = {"name": "Plate", "volume": (60 * 40 - 2 * HOLE_AREA) * 6, "bbox": [[-30, -20, 0], [30, 20, 6]]}


def hole_centres(edges):
    """Recover the two inner loops from exact edge endpoints on the z=6 end face."""
    neighbours = defaultdict(list)
    for edge in edges:
        start, end = edge.get("start"), edge.get("end")
        if not start or not end:
            return None
        if not all(math.isclose(p[2], 6) for p in (start, end)):
            continue
        # Merge roundoff at shared vertices, far below the 0.05 mm check.
        a, b = (tuple(round(x, 9) for x in p[:2]) for p in (start, end))
        neighbours[a].append(b)
        neighbours[b].append(a)
    if any(len(adjacent) != 2 for adjacent in neighbours.values()):
        return None

    loops = []
    while neighbours:
        pending = [next(iter(neighbours))]
        loop = set()
        while pending:
            point = pending.pop()
            if point not in loop:
                loop.add(point)
                pending.extend(neighbours.pop(point))
        loops.append(loop)

    outer = {(x, y) for x in (-30, 30) for y in (-20, 20)}
    if len(loops) != 3 or outer not in loops:
        return None
    loops.remove(outer)
    if any(len(loop) != 40 for loop in loops):
        return None
    # The vertex average is the centre of a regular polygon.
    return sorted(tuple(mean(axis) for axis in zip(*loop)) for loop in loops)


def control(offset, expected_pass):
    scx.new()
    sketch = scx.sketch().rect_center((0, 0), 60, 40)
    for x in (-offset, offset):
        sketch.polygon((x, 0), 40, 2.5)
    sketch.extrude(6, name="Plate")

    final = json.loads(scx.bridge().text("measure", {"summary": True}))
    body_ok, reason = check(final, [PLATE])
    centres = hole_centres(scx.cmd("model.edges", body="Plate")["edges"])
    if centres is None:
        print(f"Body: {reason}. Spacing: unevaluated (missing or ambiguous loops).")
        return False
    positions_ok = all(math.dist(point, target) <= 0.05 for point, target in zip(centres, [(-20, 0), (20, 0)]))
    spacing = math.dist(*centres)
    spacing_ok = 39.95 <= spacing <= 40.05
    print(f"Body: {reason}. Centres: {centres} mm ({'pass' if positions_ok else 'fail'}). "
          f"Spacing: {spacing:.2f} mm ({'pass' if spacing_ok else 'fail'}).")
    return body_ok and positions_ok and spacing_ok == expected_pass


if __name__ == "__main__":
    scx.HEADLESS = True
    nominal = control(20, True)
    shifted = control(20.04, False)
    sys.exit(0 if nominal and shifted else 1)
