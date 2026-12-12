# Writes swept.FCStd: "Revolved", a whole turn about z of a profile with a B-spline side (a
# surface of revolution), and "Extruded", a 10 mm extrusion of an outline with a B-spline side
# (a surface of extrusion), each a compound of the solid and the same solid moved 100 mm along
# y, as a row of identical parts from a vendor STEP is. Run inside FreeCAD as an external
# program, from this directory: `freecadcmd make_swept_fcstd.py` (made with FreeCAD 26.3).
import os

import FreeCAD
import Part
from FreeCAD import Vector

doc = FreeCAD.newDocument("Swept")


def moved(shape):
    copy = shape.translated(Vector(0, 100, 0))
    assert copy.isPartner(shape)
    return copy


side = Part.BSplineCurve()
side.interpolate([Vector(10, 0, 0), Vector(14, 0, 6), Vector(12, 0, 12), Vector(16, 0, 20)])
profile = Part.Wire([
    Part.LineSegment(Vector(0, 0, 0), Vector(10, 0, 0)).toShape(),
    side.toShape(),
    Part.LineSegment(Vector(16, 0, 20), Vector(0, 0, 20)).toShape(),
    Part.LineSegment(Vector(0, 0, 20), Vector(0, 0, 0)).toShape(),
])
revolved = doc.addObject("Part::Feature", "Revolved")
turned = Part.Solid(Part.Shell(Part.Face(profile).revolve(Vector(0, 0, 0), Vector(0, 0, 1), 360).Faces))
revolved.Shape = Part.Compound([turned, moved(turned)])

edge = Part.BSplineCurve()
edge.interpolate([Vector(40, 0, 0), Vector(46, 5, 0), Vector(52, -3, 0), Vector(60, 0, 0)])
outline = Part.Wire([
    edge.toShape(),
    Part.LineSegment(Vector(60, 0, 0), Vector(60, 20, 0)).toShape(),
    Part.LineSegment(Vector(60, 20, 0), Vector(40, 20, 0)).toShape(),
    Part.LineSegment(Vector(40, 20, 0), Vector(40, 0, 0)).toShape(),
])
extruded = doc.addObject("Part::Feature", "Extruded")
block = Part.Face(outline).extrude(Vector(0, 0, 10))
extruded.Shape = Part.Compound([block, moved(block)])

doc.recompute()
doc.saveAs(os.path.join(os.getcwd(), "swept.FCStd"))
