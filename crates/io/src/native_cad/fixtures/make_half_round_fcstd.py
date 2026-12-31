# Writes half_round.FCStd: a half round bar called "HalfRound", radius 10 mm about the Z axis,
# 20 mm high, its flat on the plane x = 0. The round face is on a cylinder whose angle starts at +X,
# so the line where that angle closes (the seam) runs up the middle of the face, not along an edge
# of it. Run inside FreeCAD as an external program, from this directory:
# `freecadcmd make_half_round_fcstd.py` (made with FreeCAD 26.3 from conda-forge).
import math
import os

import FreeCAD
import Part

V = FreeCAD.Vector

arc = Part.ArcOfCircle(Part.Circle(V(0, 0, 0), V(0, 0, 1), 10), -math.pi / 2, math.pi / 2).toShape()
flat = Part.makeLine(V(0, 10, 0), V(0, -10, 0))
shape = Part.Face(Part.Wire([arc, flat])).extrude(V(0, 0, 20))
[rounded] = [f for f in shape.Faces if isinstance(f.Surface, Part.Cylinder)]
u0, u1, _, _ = rounded.ParameterRange
seam = 2 * math.pi * math.ceil(u0 / (2 * math.pi) + 1e-9)
assert len(shape.Faces) == 4 and u0 < seam < u1, (u0, u1)
assert (rounded.Surface.value(seam, 0) - V(10, 0, 0)).Length < 1e-9, "the seam is at +X"

doc = FreeCAD.newDocument("HalfRound")
doc.addObject("Part::Feature", "HalfRound").Shape = shape
doc.recompute()
doc.saveAs(os.path.join(os.getcwd(), "half_round.FCStd"))
