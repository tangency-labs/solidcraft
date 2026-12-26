# Writes based.FCStd, saved from FreeCAD's window so the file says what is hidden: two PartDesign
# bodies that each start from a BaseFeature, a copy of a Part workbench box. "Bracket" copies the
# 40 x 20 x 10 mm box "Blank", which is hidden as FreeCAD leaves an object a body takes over, and
# stands 30 mm along y. A 10 x 10 mm square on its XY plane, with its corner at (5, 5), is padded
# 25 mm through the base and 15 mm above it; a datum plane 10 mm up holds a 6 mm circle centred at
# (30, 10) pocketed 4 mm into the base: 8000 + 1500 - 36 pi mm3. "Stock" holds only its
# BaseFeature, a copy of the shown 10 x 10 x 30 mm box "Bar" (60 mm along x), and stands at
# (60, 30, 0). Run from this directory with FreeCAD's window offscreen:
# `QT_QPA_PLATFORM=offscreen freecad make_based_fcstd.py` (made with FreeCAD 1.0.0).
import os

import FreeCAD
import FreeCADGui
import Part
import Sketcher
from FreeCAD import Placement, Rotation

V = FreeCAD.Vector


def rect(sk, w, h, x0=0, y0=0):
    pts = [V(x0, y0, 0), V(x0 + w, y0, 0), V(x0 + w, y0 + h, 0), V(x0, y0 + h, 0)]
    g = [sk.addGeometry(Part.LineSegment(pts[i], pts[(i + 1) % 4]), False) for i in range(4)]
    for i in range(4):
        sk.addConstraint(Sketcher.Constraint("Coincident", g[i], 2, g[(i + 1) % 4], 1))
    sk.addConstraint(Sketcher.Constraint("Horizontal", g[0]))
    sk.addConstraint(Sketcher.Constraint("Horizontal", g[2]))
    sk.addConstraint(Sketcher.Constraint("Vertical", g[1]))
    sk.addConstraint(Sketcher.Constraint("Vertical", g[3]))
    sk.addConstraint(Sketcher.Constraint("DistanceX", g[0], 1, g[0], 2, w))
    sk.addConstraint(Sketcher.Constraint("DistanceY", g[1], 1, g[1], 2, h))
    sk.addConstraint(Sketcher.Constraint("DistanceX", -1, 1, g[0], 1, x0))
    sk.addConstraint(Sketcher.Constraint("DistanceY", -1, 1, g[0], 1, y0))


def origin_plane(body, role):
    return next(f for f in body.Origin.OriginFeatures if f.Role == role)


doc = FreeCAD.newDocument("Based")
blank = doc.addObject("Part::Box", "Blank")
blank.Length, blank.Width, blank.Height = 40, 20, 10
bar = doc.addObject("Part::Box", "Bar")
bar.Length, bar.Width, bar.Height = 10, 10, 30
bar.Placement = Placement(V(60, 0, 0), Rotation())
doc.recompute()

body = doc.addObject("PartDesign::Body", "Body")
body.Label = "Bracket"
body.BaseFeature = blank
body.Placement = Placement(V(0, 30, 0), Rotation())
blank.Visibility = False
doc.recompute()

post = body.newObject("Sketcher::SketchObject", "PostSketch")
post.AttachmentSupport = (origin_plane(body, "XY_Plane"), [""])
post.MapMode = "FlatFace"
rect(post, 10, 10, 5, 5)
pad = body.newObject("PartDesign::Pad", "Pad")
pad.Profile = post
pad.Length = 25
doc.recompute()

top = body.newObject("PartDesign::Plane", "TopPlane")
top.AttachmentSupport = [(origin_plane(body, "XY_Plane"), "")]
top.MapMode = "FlatFace"
top.AttachmentOffset = Placement(V(0, 0, 10), Rotation())
doc.recompute()
hole = body.newObject("Sketcher::SketchObject", "HoleSketch")
hole.AttachmentSupport = (top, [""])
hole.MapMode = "FlatFace"
c = hole.addGeometry(Part.Circle(V(30, 10, 0), V(0, 0, 1), 3), False)
hole.addConstraint(Sketcher.Constraint("Diameter", c, 6))
hole.addConstraint(Sketcher.Constraint("DistanceX", -1, 1, c, 3, 30))
hole.addConstraint(Sketcher.Constraint("DistanceY", -1, 1, c, 3, 10))
doc.recompute()
pocket = body.newObject("PartDesign::Pocket", "Pocket")
pocket.Profile = hole
pocket.Length = 4
doc.recompute()

stock = doc.addObject("PartDesign::Body", "Stock")
stock.BaseFeature = bar
stock.Placement = Placement(V(60, 30, 0), Rotation())
doc.recompute()

doc.saveAs(os.path.join(os.getcwd(), "based.FCStd"))
FreeCAD.closeDocument(doc.Name)
FreeCADGui.getMainWindow().close()
