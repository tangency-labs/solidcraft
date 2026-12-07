# Writes loose_block.FCStd: one object "LooseBlock", a compound of a 10 x 20 x 30 mm box, a wire
# of the box's own first face's 4 edges, a 10 mm line clear of the box and a point clear of it.
# Run inside FreeCAD as an external program, from this directory:
# `freecadcmd make_loose_block_fcstd.py` (made with FreeCAD 26.3).
import os

import FreeCAD
import Part

doc = FreeCAD.newDocument("LooseBlock")
box = Part.makeBox(10, 20, 30)
obj = doc.addObject("Part::Feature", "LooseBlock")
obj.Shape = Part.Compound([box, Part.Wire(box.Faces[0].Edges), Part.makeLine((50, 0, 0), (60, 0, 0)), Part.Vertex(50, 0, 10)])
doc.recompute()
doc.saveAs(os.path.join(os.getcwd(), "loose_block.FCStd"))
