# Writes tied.FCStd: an Assembly workbench assembly whose joints cannot all come in, in
# millimetres. "Base" is a 100 x 60 x 10 box at the origin, grounded.
# - "Weld", fixed: "Bracket" (20 x 20 x 20) stands on the centre of the base's top face, at
#   (40, 20, 10).
# - "Hinge", revolute: "Arm" (60 x 10 x 10) lies on the bracket's top face, the centre of its
#   bottom face on the centre (50, 30, 30) of that face, not turned: its angle reads 0.
# - "Rail", slider, limits -20 to -10 mm: "Carriage" (30 x 12 x 10) stands 25 mm in front of
#   the base's front face (y = 0), so its distance reads -25 mm, outside its limits.
# - "Loose", revolute: "Stray" (10 x 10 x 10) stands on the base's top face at (70, 40, 10), the
#   centre (75, 45, 10) of its bottom face 25 mm and 15 mm off the centre (50, 30, 10) of the
#   base's top face: the two frames are not on one axis.
# - "Off", revolute, switched off: "Spare" (10 x 10 x 10) hangs under the centre of the base's
#   bottom face, at (45, 25, -10).
# The references are set as properties and the joints' frames taken from them, and the assembly
# is neither recomputed nor solved after that: every part stays where it is placed here.
# Run from this directory: `freecadcmd make_tied_fcstd.py` (made with FreeCAD 1.0.0).
import os

import FreeCAD
import JointObject
from FreeCAD import Placement, Rotation

V = FreeCAD.Vector

doc = FreeCAD.newDocument("Tied")
assembly = doc.addObject("Assembly::AssemblyObject", "Assembly")
joints = assembly.newObject("Assembly::JointGroup", "Joints")


def box(name, size, at):
    b = assembly.newObject("Part::Box", name)
    b.Length, b.Width, b.Height = size
    b.Placement = Placement(V(*at), Rotation())
    return b


base = box("Base", (100, 60, 10), (0, 0, 0))
box("Bracket", (20, 20, 20), (40, 20, 10))
box("Arm", (60, 10, 10), (20, 25, 30))
box("Carriage", (30, 12, 10), (35, -37, 0))
box("Stray", (10, 10, 10), (70, 40, 10))
box("Spare", (10, 10, 10), (45, 25, -10))
doc.recompute()

JointObject.GroundedJoint(joints.newObject("App::FeaturePython", "GroundedJoint"), base)


def joint(name, kind, first, second):
    j = joints.newObject("App::FeaturePython", name)
    JointObject.Joint(j, JointObject.JointTypes.index(kind))
    j.Label = name
    j.Reference1 = [assembly, [first, first]]
    j.Reference2 = [assembly, [second, second]]
    j.Proxy.updateJCSPlacements(j)
    return j


joint("Weld", "Fixed", "Base.Face6", "Bracket.Face5")
joint("Hinge", "Revolute", "Arm.Face5", "Bracket.Face6")
rail = joint("Rail", "Slider", "Base.Face3", "Carriage.Face4")
rail.LengthMin, rail.LengthMax = -20, -10
rail.EnableLengthMin = rail.EnableLengthMax = True
joint("Loose", "Revolute", "Stray.Face5", "Base.Face6")
off = joint("Off", "Revolute", "Spare.Face6", "Base.Face5")
off.Activated = False

for name, at in (("Bracket", (40, 20, 10)), ("Arm", (20, 25, 30)), ("Carriage", (35, -37, 0)), ("Stray", (70, 40, 10)), ("Spare", (45, 25, -10))):
    if (doc.getObject(name).Placement.Base - V(*at)).Length > 1e-9:
        raise RuntimeError(name + " moved")

doc.saveAs(os.path.join(os.path.dirname(os.path.abspath(__file__)), "tied.FCStd"))
