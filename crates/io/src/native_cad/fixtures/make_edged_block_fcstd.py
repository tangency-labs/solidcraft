# Writes edged_block.FCStd: one object "EdgedBlock", a compound of a 10 x 20 x 30 mm box and,
# again, the box's own 12 edges, as a compound made from a vendor STEP can hold. Run inside
# FreeCAD as an external program, from this directory: `freecadcmd make_edged_block_fcstd.py`
# (made with FreeCAD 26.3).
import os

import FreeCAD
import Part

doc = FreeCAD.newDocument("EdgedBlock")
box = Part.makeBox(10, 20, 30)
obj = doc.addObject("Part::Feature", "EdgedBlock")
obj.Shape = Part.Compound([box] + box.Edges)
doc.recompute()
doc.saveAs(os.path.join(os.getcwd(), "edged_block.FCStd"))
