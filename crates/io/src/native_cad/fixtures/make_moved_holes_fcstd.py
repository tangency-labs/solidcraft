# Writes turned_holes.FCStd and stale_holes.FCStd: in each a 60 x 40 x 10 mm plate about the Z axis,
# from z = 0, padded from a sketch, with two 4 mm holes along Z pocketed right through at
# (-12, 0) and (12, 0). Holes at (0, -12) and (0, 12) instead would give the same volume, area,
# extent and centroid, so only the place of the holes tells a wrong import.
#
# "TurnedHoles": the hole sketch draws its circles at (0, -12) and (0, 12) and is turned 90 degrees
# about Z on the plate.
#
# "StaleHoles": the hole sketch drew them at (-12, 0) and (12, 0); after the last recompute they were
# moved to (0, -12) and (0, 12), and the file was saved as it was. It shows the old holes until
# FreeCAD recomputes it.
#
# Run inside FreeCAD as an external program, from this directory:
# `freecadcmd make_moved_holes_fcstd.py` (made with FreeCAD 26.3 from conda-forge).
import math
import os

import FreeCAD
import Part
import Sketcher

V = FreeCAD.Vector


def holes_at(shape):
    faces = [f for f in shape.Faces if isinstance(f.Surface, Part.Cylinder)]
    return sorted((round(f.Surface.Center.x, 6), round(f.Surface.Center.y, 6)) for f in faces)


def plate(name, drawn, turn):
    doc = FreeCAD.newDocument(name)
    body = doc.addObject("PartDesign::Body", name)
    xy = [(f, [""]) for f in body.Origin.OriginFeatures if f.Role == "XY_Plane"][0]

    outline = body.newObject("Sketcher::SketchObject", "Outline")
    outline.AttachmentSupport = xy
    outline.MapMode = "FlatFace"
    c = [V(-30, -20, 0), V(30, -20, 0), V(30, 20, 0), V(-30, 20, 0)]
    for i in range(4):
        outline.addGeometry(Part.LineSegment(c[i], c[(i + 1) % 4]), False)
    for i in range(4):
        outline.addConstraint(Sketcher.Constraint("Coincident", i, 2, (i + 1) % 4, 1))
    pad = body.newObject("PartDesign::Pad", "Pad")
    pad.Profile = outline
    pad.Length = 10
    body.Tip = pad
    outline.Visibility = False

    holes = body.newObject("Sketcher::SketchObject", "HoleSketch")
    holes.AttachmentSupport = xy
    holes.MapMode = "FlatFace"
    holes.AttachmentOffset = FreeCAD.Placement(V(0, 0, 10), FreeCAD.Rotation(V(0, 0, 1), turn))
    for x, y in drawn:
        holes.addGeometry(Part.Circle(V(x, y, 0), V(0, 0, 1), 2), False)
    pocket = body.newObject("PartDesign::Pocket", "Holes")
    pocket.Profile = holes
    pocket.Type = "ThroughAll"
    body.Tip = pocket
    holes.Visibility = False
    doc.recompute()
    assert pocket.isValid() and abs(body.Shape.Volume - (24000 - 80 * math.pi)) < 1e-6
    assert holes_at(body.Shape) == [(-12, 0), (12, 0)], holes_at(body.Shape)
    return doc, body, holes


def save(doc, file):
    doc.saveAs(os.path.join(os.getcwd(), file))


save(plate("TurnedHoles", [(0, -12), (0, 12)], 90)[0], "turned_holes.FCStd")

doc, body, holes = plate("StaleHoles", [(-12, 0), (12, 0)], 0)
holes.Geometry = [Part.Circle(V(0, y, 0), V(0, 0, 1), 2) for y in (-12, 12)]
assert holes_at(body.Shape) == [(-12, 0), (12, 0)], "not recomputed"
save(doc, "stale_holes.FCStd")
