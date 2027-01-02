# Writes faces_apart.FCStd and faces_within_tolerance.FCStd: objects that are compounds of single
# faces, each with edges and vertices of its own, so that nothing in the file says which faces meet.
#
# faces_apart.FCStd, exact to rounding:
# "Block": all 7 faces of a 60 x 40 x 20 mm block with a half ball of radius 6 sunk into its top at
# (30, 20), each face in its own colour (COLOURS below, in the order of the faces).
# "Open": the block at x = 100 without its face at x = 160: 6 faces.
# "Left" and "Right": two 20 mm cubes at x = 200 and x = 220 that touch in a whole face.
#
# faces_within_tolerance.FCStd: "Moved", the faces of the block each moved by 0.004 mm in a direction
# of its own, its edges and vertices with a tolerance of 0.005 mm.
#
# Run from this directory with FreeCAD's window offscreen: `QT_QPA_PLATFORM=offscreen freecad
# make_faces_apart_fcstd.py` (made with FreeCAD 26.3 from conda-forge).
import math
import os

import FreeCAD
import FreeCADGui
import Part

V = FreeCAD.Vector
COLOURS = [(1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0), (1.0, 1.0, 0.0), (0.0, 1.0, 1.0), (1.0, 0.0, 1.0), (1.0, 0.6, 0.0)]


def block(at):
    b = Part.makeBox(60, 40, 20, at).cut(Part.makeSphere(6, at + V(30, 20, 20)))
    assert len(b.Faces) == 7 and abs(b.Volume - (48000 - 2 / 3 * math.pi * 6**3)) < 1e-6, (len(b.Faces), b.Volume)
    return b


def apart(faces):
    """`faces` as a compound in which no two of them share an edge."""
    c = Part.Compound([f.copy() for f in faces])
    assert len(c.Edges) == sum(len(f.Edges) for f in faces), "no edge is shared"
    return c


def add(doc, name, shape):
    o = doc.addObject("Part::Feature", name)
    o.Shape = shape
    return o


def save(doc, name):
    doc.recompute()
    doc.saveAs(os.path.join(os.getcwd(), name + ".FCStd"))
    FreeCAD.closeDocument(doc.Name)


doc = FreeCAD.newDocument("FacesApart")
painted = add(doc, "Block", apart(block(V(0, 0, 0)).Faces))
add(doc, "Open", apart([f for f in block(V(100, 0, 0)).Faces if abs(f.CenterOfMass.x - 160) > 1e-6]))
add(doc, "Left", apart(Part.makeBox(20, 20, 20, V(200, 0, 0)).Faces))
add(doc, "Right", apart(Part.makeBox(20, 20, 20, V(220, 0, 0)).Faces))
assert len(doc.Open.Shape.Faces) == 6
painted.ViewObject.DiffuseColor = COLOURS
save(doc, "faces_apart")

doc = FreeCAD.newDocument("FacesWithinTolerance")
turns = [(k * 2.4, math.asin(k / 3.5 - 6 / 7)) for k in range(7)]
moves = [V(math.cos(a) * math.cos(h), math.sin(a) * math.cos(h), math.sin(h)) * 0.004 for a, h in turns]
moved = apart([block(at).Faces[k] for k, at in enumerate(moves)])
moved.fixTolerance(0.005)
add(doc, "Moved", moved)
save(doc, "faces_within_tolerance")
FreeCADGui.getMainWindow().close()
