# Writes sketch_only.FCStd and empty_body.FCStd, two FreeCAD files with no solid (#26882).
# sketch_only.FCStd: a PartDesign body called "Plate" that holds one sketch, "Outline", and no
# Pad: a fully constrained 30 x 20 mm rectangle on the XY plane with a 4 mm radius circle
# centred at (15, 10). The sketch's internal faces are turned off (MakeInternals), so the file
# holds the sketch's edges and no face at all.
# empty_body.FCStd: a PartDesign body called "Empty" with nothing in it: no solid and no sketch.
# Run inside FreeCAD as an external program, from this directory:
# `freecadcmd make_sketch_only_fcstd.py` (made with FreeCAD 26.3).
import os

import FreeCAD
import Part
import Sketcher

V = FreeCAD.Vector


def rect(sk, w, h):
    pts = [V(0, 0, 0), V(w, 0, 0), V(w, h, 0), V(0, h, 0)]
    g = [sk.addGeometry(Part.LineSegment(pts[i], pts[(i + 1) % 4]), False) for i in range(4)]
    for i in range(4):
        sk.addConstraint(Sketcher.Constraint("Coincident", g[i], 2, g[(i + 1) % 4], 1))
    sk.addConstraint(Sketcher.Constraint("Horizontal", g[0]))
    sk.addConstraint(Sketcher.Constraint("Horizontal", g[2]))
    sk.addConstraint(Sketcher.Constraint("Vertical", g[1]))
    sk.addConstraint(Sketcher.Constraint("Vertical", g[3]))
    sk.addConstraint(Sketcher.Constraint("DistanceX", g[0], 1, g[0], 2, w))
    sk.addConstraint(Sketcher.Constraint("DistanceY", g[1], 1, g[1], 2, h))
    sk.addConstraint(Sketcher.Constraint("Coincident", -1, 1, g[0], 1))


doc = FreeCAD.newDocument("SketchOnly")
body = doc.addObject("PartDesign::Body", "Body")
body.Label = "Plate"
sk = body.newObject("Sketcher::SketchObject", "Outline")
sk.AttachmentSupport = (next(f for f in body.Origin.OriginFeatures if f.Role == "XY_Plane"), [""])
sk.MapMode = "FlatFace"
if hasattr(sk, "MakeInternals"):
    sk.MakeInternals = False
rect(sk, 30, 20)
c = sk.addGeometry(Part.Circle(V(15, 10, 0), V(0, 0, 1), 4), False)
sk.addConstraint(Sketcher.Constraint("Radius", c, 4))
sk.addConstraint(Sketcher.Constraint("DistanceX", -1, 1, c, 3, 15))
sk.addConstraint(Sketcher.Constraint("DistanceY", -1, 1, c, 3, 10))
doc.recompute()
doc.saveAs(os.path.join(os.getcwd(), "sketch_only.FCStd"))

empty = FreeCAD.newDocument("EmptyBody")
body = empty.addObject("PartDesign::Body", "Body")
body.Label = "Empty"
empty.recompute()
empty.saveAs(os.path.join(os.getcwd(), "empty_body.FCStd"))
