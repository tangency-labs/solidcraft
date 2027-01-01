# Writes coloured_parts.FCStd: four 10 x 20 x 30 mm boxes with their corner on the X axis, and an
# instance (App::Link) of one of them. The colours are the window's:
#
# "Unpainted" at x = 0: the colour FreeCAD gives a new part, (173, 181, 189).
# "Painted" at x = 20: each face in its own colour (COLOURS below, by the way it faces), 30 %
# transparent.
# "Glass" at x = 40: blue (0, 102, 204), 60 % transparent.
# "Black" at x = 60: black (0, 0, 0) all over.
# "GlassTurned": the glass box from the origin, turned 90 degrees about Z, then moved by
# (100, 0, 0), so that it fills x 80..100, y 0..10.
#
# Run from this directory with FreeCAD's window offscreen: `QT_QPA_PLATFORM=offscreen freecad
# make_coloured_parts_fcstd.py` (made with FreeCAD 26.3 from conda-forge).
import os

import FreeCAD
import FreeCADGui
import Part  # noqa: F401  (loads the Part workbench)

V = FreeCAD.Vector
COLOURS = {
    (-1, 0, 0): (1.0, 0.0, 0.0),
    (1, 0, 0): (0.0, 1.0, 0.0),
    (0, -1, 0): (0.0, 0.0, 1.0),
    (0, 1, 0): (1.0, 1.0, 0.0),
    (0, 0, -1): (0.0, 1.0, 1.0),
    (0, 0, 1): (0.0, 0.0, 0.0),
}

doc = FreeCAD.newDocument("ColouredParts")


def box(name, x):
    b = doc.addObject("Part::Box", name)
    b.Length, b.Width, b.Height = 10, 20, 30
    b.Placement.Base = V(x, 0, 0)
    doc.recompute()
    return b


def colour(face):
    n = face.normalAt(0, 0)
    return COLOURS[(round(n.x), round(n.y), round(n.z))]


unpainted = box("Unpainted", 0)
assert [round(c * 255) for c in unpainted.ViewObject.ShapeColor[:3]] == [173, 181, 189]
painted = box("Painted", 20)
painted.ViewObject.DiffuseColor = [colour(f) for f in painted.Shape.Faces]
painted.ViewObject.Transparency = 30
glass = box("Glass", 40)
glass.ViewObject.ShapeColor = (0.0, 0.4, 0.8)
glass.ViewObject.Transparency = 60
box("Black", 60).ViewObject.ShapeColor = (0.0, 0.0, 0.0)
turned = doc.addObject("App::Link", "GlassTurned")
turned.LinkedObject = glass
turned.Placement = FreeCAD.Placement(V(100, 0, 0), FreeCAD.Rotation(V(0, 0, 1), 90))
doc.recompute()
b = Part.getShape(turned).BoundBox
assert max(abs(b.XMin - 80), abs(b.XMax - 100), abs(b.YMin), abs(b.YMax - 10)) < 1e-6
doc.saveAs(os.path.join(os.getcwd(), "coloured_parts.FCStd"))
FreeCAD.closeDocument(doc.Name)
FreeCADGui.getMainWindow().close()
