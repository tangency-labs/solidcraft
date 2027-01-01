# Writes painted_box.FCStd: a 30 x 20 x 10 mm box called "PaintedBox" from the origin, blue
# (0, 102, 204), its top face orange (255, 51, 0) and its face at x = 30 black (0, 0, 0); and two
# instances of it (App::Link): "Moved" by (50, 0, 0), and "Turned" 90 degrees about Z, then by
# (0, 40, 0), so that it fills x -20..0, y 40..70. The colours are the window's: run from this
# directory with FreeCAD's window offscreen: `QT_QPA_PLATFORM=offscreen freecad
# make_painted_box_fcstd.py` (made with FreeCAD 26.3 from conda-forge).
import os

import FreeCAD
import FreeCADGui
import Part  # noqa: F401  (loads the Part workbench)

V = FreeCAD.Vector
BLUE, ORANGE, BLACK = (0.0, 0.4, 0.8), (1.0, 0.2, 0.0), (0.0, 0.0, 0.0)

doc = FreeCAD.newDocument("PaintedBox")
box = doc.addObject("Part::Box", "PaintedBox")
box.Length, box.Width, box.Height = 30, 20, 10
doc.recompute()


def colour(face):
    c = face.CenterOfMass
    if abs(c.z - 10) < 1e-9:
        return ORANGE
    return BLACK if abs(c.x - 30) < 1e-9 else BLUE


box.ViewObject.ShapeColor = BLUE
box.ViewObject.DiffuseColor = [colour(f) for f in box.Shape.Faces]

moved = doc.addObject("App::Link", "Moved")
moved.LinkedObject = box
moved.Placement = FreeCAD.Placement(V(50, 0, 0), FreeCAD.Rotation())
turned = doc.addObject("App::Link", "Turned")
turned.LinkedObject = box
turned.Placement = FreeCAD.Placement(V(0, 40, 0), FreeCAD.Rotation(V(0, 0, 1), 90))
doc.recompute()
doc.saveAs(os.path.join(os.getcwd(), "painted_box.FCStd"))
FreeCADGui.getMainWindow().close()
