#!/usr/bin/env python3
"""Designs whose timelines grow with N, to time a long design's commands and weigh its memory (#27041).

    python3 scripts/dev/long-design-cases.py OUT [N]...

Writes OUT/<kind>_<N>.json for each kind and each N (400, 800 and 1600 unless given), scripts for
`solidcraft-cli run`. Each kind works another part of the evaluation of a timeline: run one at two
or three sizes, and see whether its time and memory grow with N or with its square. How to
measure with them, and what they gave: `docs/perf.md`, "A long design".
"""

import json
import sys
from pathlib import Path


def step(command, **params):
    return {"command": command, "params": params}


def place(i, row=40):
    """Where part `i` stands, in rows of `row`."""
    return (i % row) * 30.0, (i // row) * 30.0


def box(i, x, y, length=20, width=20):
    return step(
        "solid.box", corner=[x, y, 0], length=length, width=width, height=20, operation="new", body_name=f"B{i}", name=f"B{i}"
    )


def move(i, body, up):
    return step("solid.move", bodies=[f"B{body}"], translate=[0, 0, up], name=f"M{i}")


def boxes_moves(n, moves):
    """Boxes, then moves of them one by one."""
    return [box(i, *place(i)) for i in range(n)] + [move(i, i % n, 5 + i % 7) for i in range(moves)]


def components(n, moves):
    """A component for each box, then moves of the boxes."""
    steps = []
    for i in range(n):
        steps += [step("component.create", name=f"C{i}"), box(i, *place(i)), step("component.activate.parent")]
    return steps + [move(i, i % n, 3) for i in range(moves)]


def cuts(n):
    """Boxes, each cut by a cylinder of its own."""
    steps = []
    for i in range(n):
        x, y = place(i)
        hole = step(
            "solid.cylinder", radius=4, height=30, base=[x + 10, y + 10, -5], operation="cut", targets=[f"B{i}"], name=f"H{i}"
        )
        steps += [box(i, x, y), hole]
    return steps


def edits(n, changes):
    """Boxes and moves, then a feature of the middle changed again and again."""
    changed = [step("timeline.edit", feature=f"B{(n // 2 + j) % n}", set={"height": 21 + j % 4}) for j in range(changes)]
    return boxes_moves(n, n // 2) + changed


def fillets(n):
    """Boxes, each with one edge rounded."""
    steps = []
    for i in range(n):
        x, y = place(i)
        steps += [box(i, x, y), step("solid.fillet", body=f"B{i}", edges=[[x, y, 10]], radius=2 + i % 3, name=f"R{i}")]
    return steps


def params(n, changes):
    """Parameters, each the size of a box of its own, then changed one by one from the last."""

    def value(i):
        return f"{10 + i % 9} mm" if i % 3 else (f"p{i - 1} + 1 mm" if i else "10 mm")

    steps = [step("parameters.add", name=f"p{i}", expression=value(i)) for i in range(n)]
    steps += [box(i, *place(i), length=f"p{i}", width=f"p{i} + 2 mm") for i in range(n)]
    return steps + [step("parameters.change", name=f"p{(n - 1 - 7 * j) % n}", expression=f"{12 + j % 5} mm") for j in range(changes)]


def patterns(n):
    """Boxes, each repeated five times in a row."""
    steps = []
    for i in range(n):
        x, y = place(i, 8)
        copies = step("solid.pattern.rectangular", bodies=[f"B{i}"], dir1=[1, 0, 0], count1=5, spacing1=28, name=f"P{i}")
        steps += [box(i, x * 6, y * 4), copies]
    return steps


def plate_holes(n, row=20):
    """One plate drilled hole after hole: every feature changes the same body."""
    plate = step(
        "solid.box",
        corner=[0, 0, 0],
        length=row * 10,
        width=(n // row + 1) * 10,
        height=5,
        operation="new",
        body_name="Plate",
        name="Plate",
    )
    at = [[5 + 10 * (i % row), 5 + 10 * (i // row), 5] for i in range(n)]
    return [plate] + [step("solid.hole", position=at[i], diameter=3 + 0.1 * (i % 5), name=f"H{i}") for i in range(n)]


def sketches(n):
    """Sketches of a rectangle and a circle, each extruded."""
    steps = []
    for i in range(n):
        x, y = place(i)
        steps += [
            step("sketch.create", plane="XY", name=f"S{i}"),
            step("sketch.rectangle.two_point", p0=[x, y], p1=[x + 20, y + 14]),
            step("sketch.circle.center", center=[x + 10, y + 7], radius=3),
            step("sketch.finish"),
            step("solid.extrude", sketch=f"S{i}", distance=6 + i % 5, operation="new", body_name=f"B{i}", name=f"E{i}"),
        ]
    return steps


# As many commands as a session keeps to undo (`MAX_UNDO`, crates/engine/src/lib.rs).
KEPT = 200


def undo_redo(n, back):
    """Boxes and moves, then as many commands undone one by one and done again, in rounds of those kept."""
    steps = [box(i, *place(i)) for i in range(n)] + [move(i, i, 5) for i in range(back)]
    for start in range(0, back, KEPT):
        count = min(KEPT, back - start)
        steps += [step("edit.undo")] * count + [step("edit.redo")] * count
    return steps


KINDS = {
    "boxes_moves": lambda n: boxes_moves(n, 3 * n // 4),
    "components": lambda n: components(n // 2, n // 2),
    "cuts": lambda n: cuts(n // 2),
    "edits": lambda n: edits(n // 2, n // 8),
    "fillets": lambda n: fillets(n // 2),
    "params": lambda n: params(n // 2, n // 4),
    "patterns": lambda n: patterns(n // 8),
    "plate_holes": lambda n: plate_holes(n // 4),
    "sketches": lambda n: sketches(n // 4),
    "undo_redo": lambda n: undo_redo(n, n // 4),
}


def main():
    if len(sys.argv) < 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    for n in [int(arg) for arg in sys.argv[2:]] or [400, 800, 1600]:
        for kind, make in KINDS.items():
            steps = make(n)
            (out / f"{kind}_{n}.json").write_text(json.dumps(steps), encoding="utf-8")
            print(f"{kind}_{n}.json: {len(steps)} commands")


if __name__ == "__main__":
    main()
