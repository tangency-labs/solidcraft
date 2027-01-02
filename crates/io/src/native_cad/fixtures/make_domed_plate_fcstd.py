# Writes domed_plate.FCStd: a plate of 60 x 40 x 10 mm with a ball of radius 12 mm joined, its centre
# at (30, 20, 12) mm. The ball's top point lies 0.0015 mm beside the top of its axis both across its
# seam and along it, and its vertex states a tolerance that holds it to the seam, while every other
# vertex, edge and face keeps 1e-7 mm. The part is domed_plate.step with its top point moved there.
# Run inside FreeCAD as an external program, from this directory:
# `freecadcmd make_domed_plate_fcstd.py` (made with FreeCAD 26.3 from conda-forge).
import os
import tempfile

import FreeCAD
import Part

OFF = 0.0015
POINT = "CARTESIAN_POINT('',(30.002,20.0,24.0));"

with open("domed_plate.step", encoding="utf-8") as f:
    text = f.read()
assert text.count(POINT) == 1
with tempfile.TemporaryDirectory() as d:
    path = os.path.join(d, "plate.step")
    with open(path, "w", encoding="utf-8") as f:
        f.write(text.replace(POINT, f"CARTESIAN_POINT('',({30 + OFF},{20 + OFF},24.0));"))
    shape = Part.Shape()
    shape.read(path)

[solid] = shape.Solids
[top] = [v for v in solid.Vertexes if (v.Point - FreeCAD.Vector(30, 20, 24)).Length < 0.01]
others = [s.Tolerance for s in solid.Vertexes + solid.Edges + solid.Faces if s.Tolerance != top.Tolerance]
assert OFF <= top.Tolerance < 1.1 * OFF, top.Tolerance
assert solid.isValid() and len(solid.Faces) == 7 and max(others) <= 1e-7, others

doc = FreeCAD.newDocument("DomedPlate")
doc.addObject("Part::Feature", "DomedPlate").Shape = solid
doc.recompute()
doc.saveAs(os.path.join(os.getcwd(), "domed_plate.FCStd"))
