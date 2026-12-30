# Writes dish.FCStd and trough.FCStd, two solids with a face no plane, cylinder, cone, sphere or
# torus gives. Run inside FreeCAD as an external program, from this directory:
# `freecadcmd make_curved_walls_fcstd.py` (made with FreeCAD 26.3 from conda-forge).
#
# "Dish": the parabola z = x^2 / 20 for x 0..10 turned once about the Z axis and closed by the disc
# at z = 5, all moved by (30, 0, 0): a surface of revolution, saved with a placement.
#
# "Trough": the parabola y = x^2 / 20 for x -10..10 extruded 20 mm along Z, thickened by 2 mm on
# its outside: the outer face is an offset surface of the extruded one.
import math
import os

import FreeCAD
import Part

V = FreeCAD.Vector


def parabola(across, along):
    p = Part.Parabola()
    p.Location = V(0, 0, 0)
    p.Axis = along.cross(across) * -1
    p.Focal = 5
    p.XAxis = along
    return p


def save(name, shape, placement=None):
    assert shape.isValid() and shape.ShapeType == "Solid", (name, shape.ShapeType)
    doc = FreeCAD.newDocument(name)
    o = doc.addObject("Part::Feature", name)
    o.Shape = shape
    if placement:
        o.Placement = placement
    doc.recompute()
    doc.saveAs(os.path.join(os.getcwd(), name.lower() + ".FCStd"))


def points(curve, a, b):
    print([tuple(round(c, 6) for c in curve.value(t)) for t in (a, b)])


curve = parabola(V(1, 0, 0), V(0, 0, 1))
points(curve, 0, 10)
side = 1 if curve.value(10).x > 0 else -1
arc = Part.Edge(curve, min(0, side * 10), max(0, side * 10))
lid = Part.makeLine(V(0, 0, 5), V(10, 0, 5))
axis = Part.makeLine(V(0, 0, 0), V(0, 0, 5))
dish = Part.Face(Part.Wire(Part.__sortEdges__([arc, lid, axis]))).revolve(V(0, 0, 0), V(0, 0, 1), 360)
print("dish", dish.ShapeType, [type(f.Surface).__name__ for f in dish.Faces], dish.Volume, 250 * math.pi)
save("Dish", dish, FreeCAD.Placement(V(30, 0, 0), FreeCAD.Rotation()))

curve = parabola(V(1, 0, 0), V(0, 1, 0))
points(curve, -10, 10)
inner = Part.Edge(curve, -10, 10).extrude(V(0, 0, 20))
length = 10 * (math.sqrt(2) + math.asinh(1))
for d in (2, -2):
    wall = inner.makeOffsetShape(d, 1e-7, fill=True)
    outside = abs(wall.Volume - (2 * length + math.pi) * 20) < 1e-3
    print(d, wall.ShapeType, [type(f.Surface).__name__ for f in wall.Faces], wall.Volume, (2 * length + math.pi) * 20, wall.BoundBox)
    if outside:
        break
assert outside, "thickened on the outside"
save("Trough", wall if wall.ShapeType == "Solid" else wall.Solids[0])
