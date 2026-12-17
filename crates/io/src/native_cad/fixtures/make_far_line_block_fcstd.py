# Writes far_line_block.FCStd: a 10 x 20 x 30 mm box called "FarLineBlock" whose twelve edges lie
# on lines held from points 705.7 m back along them, at parameters of that size, as a FreeCAD part
# can hold its edges (a line's parameter is measured from a point anywhere along it), and placed
# by a turn and a move. Moving such a record rounds its far points into its edges. Run inside
# FreeCAD as an external program, from this directory: `freecadcmd make_far_line_block_fcstd.py`
# (made with FreeCAD 1.1.4).
import os

import FreeCAD
import Part

FAR = 705703.881332668
SIZE = (10.0, 20.0, 30.0)


def corner(c):
    return FreeCAD.Vector(
        SIZE[0] if c & 1 else 0.0,
        SIZE[1] if c & 2 else 0.0,
        SIZE[2] if c & 4 else 0.0,
    )


edges = {}


def edge(a, b):
    key = (min(a, b), max(a, b))
    if key not in edges:
        p, q = corner(key[0]), corner(key[1])
        length = (q - p).Length
        unit = (q - p) * (1.0 / length)
        origin = p - unit * FAR
        edges[key] = Part.Line(origin, origin + unit).toShape(FAR, FAR + length)
    return edges[key]


# Each face's corners, round its boundary.
FACES = [
    (0, 2, 3, 1),
    (4, 5, 7, 6),
    (0, 1, 5, 4),
    (2, 6, 7, 3),
    (0, 4, 6, 2),
    (1, 3, 7, 5),
]
faces = []
for ring in FACES:
    wire = Part.Wire([edge(ring[k], ring[(k + 1) % 4]) for k in range(4)])
    faces.append(Part.Face(wire))
solid = Part.Solid(Part.Shell(faces))
if solid.Volume < 0:
    solid.reverse()
assert solid.isValid(), "the box is not a valid solid"
solid.check(True)  # The deeper BOP check must pass too, including curve-on-surface consistency.
assert abs(solid.Volume - 6000.0) < 1e-6, solid.Volume
# Every edge still on its far-held line.
for e in solid.Edges:
    assert abs(e.FirstParameter - FAR) < 1.0, (e.FirstParameter, e.LastParameter)

doc = FreeCAD.newDocument("FarLineBlock")
# The block is placed by a turn of 37 degrees about (1, 2, 3) and a move. FreeCAD keeps the shape
# in its own frame and the placement beside it (`location1` in the brp), and the reader keeps that
# placement for the record and moves the record by it after reading it: the far points are rounded
# then, each of their coordinates on its own, and the parameter carries that rounding into the
# edges. (The part this came from had a near quarter turn; a turn that mixes every coordinate makes
# the rounding certain for each edge rather than for some.)
block = doc.addObject("Part::Feature", "FarLineBlock")
block.Shape = solid
block.Placement = FreeCAD.Placement(
    FreeCAD.Vector(148.881340961796, -122.572491537812, 169.47097972195),
    FreeCAD.Rotation(FreeCAD.Vector(1.0, 2.0, 3.0), 37.0),
)
doc.recompute()
doc.saveAs(os.path.join(os.getcwd(), "far_line_block.FCStd"))
