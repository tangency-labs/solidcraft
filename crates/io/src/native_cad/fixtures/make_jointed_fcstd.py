# Writes jointed.FCStd: an Assembly workbench assembly of five parts, in millimetres.
# "Base" is a 100 x 60 x 10 box at the origin, grounded. Four joints tie the others to it:
# - "Hinge", revolute, limits -45 to 60 degrees: "Arm" (80 x 20 x 10) lies on the base's top
#   face, the centre of its bottom face on the centre (50, 30, 10) of that face, turned 30
#   degrees about z. The arm is the joint's first side, so its angle reads -30 degrees.
# - "Rail", slider, limits -40 to -10 mm: "Carriage" (30 x 12 x 10) stands 25 mm in front of
#   the base's front face (y = 0), its back face towards it. The joint's axis runs along +y, so
#   its distance reads -25 mm.
# - "Sleeve", cylindrical, only a maximum of 50 mm: "Pin", a link to the cylinder "PinShape"
#   (radius 4, height 30) kept outside the assembly, runs along +x from 12 mm off the base's
#   right face (x = 100) at (112, 30, 5), spun 20 degrees about its axis: -160 degrees, 12 mm.
# - "Weld", fixed: "Knob" (10 x 10 x 10) stands on the centre of the base's top face.
# The references are set as properties and the joints' frames taken from them, so no part is
# moved to meet another; the assembly solves as it is.
# Run from this directory: `freecadcmd make_jointed_fcstd.py` (made with FreeCAD 1.0.0).
import os

import FreeCAD
import JointObject
from FreeCAD import Placement, Rotation

V = FreeCAD.Vector

doc = FreeCAD.newDocument("Jointed")
assembly = doc.addObject("Assembly::AssemblyObject", "Assembly")
joints = assembly.newObject("Assembly::JointGroup", "Joints")


def box(name, size, placement):
    b = assembly.newObject("Part::Box", name)
    b.Length, b.Width, b.Height = size
    b.Placement = placement
    return b


base = box("Base", (100, 60, 10), Placement())
turn = Rotation(V(0, 0, 1), 30)
box("Arm", (80, 20, 10), Placement(V(50, 30, 10) - turn.multVec(V(40, 10, 0)), turn))
box("Carriage", (30, 12, 10), Placement(V(35, -37, 0), Rotation()))
box("Knob", (10, 10, 10), Placement(V(45, 25, 10), Rotation()))
shape = doc.addObject("Part::Cylinder", "PinShape")
shape.Radius, shape.Height = 4, 30
pin = assembly.newObject("App::Link", "Pin")
pin.LinkedObject = shape
pin.Placement = Placement(V(112, 30, 5), Rotation(V(1, 0, 0), 20).multiply(Rotation(V(0, 1, 0), 90)))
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


hinge = joint("Hinge", "Revolute", "Arm.Face5", "Base.Face6")
hinge.AngleMin, hinge.AngleMax = -45, 60
hinge.EnableAngleMin = hinge.EnableAngleMax = True
rail = joint("Rail", "Slider", "Base.Face3", "Carriage.Face4")
rail.LengthMin, rail.LengthMax = -40, -10
rail.EnableLengthMin = rail.EnableLengthMax = True
sleeve = joint("Sleeve", "Cylindrical", "Base.Face2", "Pin.Edge2")
sleeve.LengthMax = 50
sleeve.EnableLengthMax = True
joint("Weld", "Fixed", "Base.Face6", "Knob.Face5")
doc.recompute()
if assembly.solve() != 0:
    raise RuntimeError("the assembly does not solve")
doc.recompute()

doc.saveAs(os.path.join(os.path.dirname(os.path.abspath(__file__)), "jointed.FCStd"))
