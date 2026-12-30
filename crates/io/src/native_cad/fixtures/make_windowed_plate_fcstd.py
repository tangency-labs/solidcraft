# Writes windowed_plate.FCStd: a 40 x 30 x 5 mm plate from the origin, called "WindowedPlate", with
# a 10 mm round hole about (12, 15) and an 8 x 6 mm window about (28, 15), both right through. Its
# top and its bottom are one plane face each, trimmed by an outline and two inner loops. Run inside
# FreeCAD as an external program, from this directory: `freecadcmd make_windowed_plate_fcstd.py`
# (made with FreeCAD 26.3 from conda-forge).
import os

import FreeCAD
import Part

V = FreeCAD.Vector

plate = Part.makeBox(40, 30, 5)
hole = Part.makeCylinder(5, 5, V(12, 15, 0))
window = Part.makeBox(8, 6, 5, V(24, 12, 0))
shape = plate.cut(hole).cut(window)
assert len(shape.Faces) == 11 and sorted(len(f.Wires) for f in shape.Faces)[-2:] == [3, 3]

doc = FreeCAD.newDocument("WindowedPlate")
doc.addObject("Part::Feature", "WindowedPlate").Shape = shape
doc.recompute()
doc.saveAs(os.path.join(os.getcwd(), "windowed_plate.FCStd"))
