# Writes nested.FCStd: an Assembly workbench assembly that holds an assembly, in millimetres.
# "Base" is a 100 x 60 x 10 box at the origin, grounded. The assembly "Sub" inside the top
# assembly holds two boxes:
# - "Post" (20 x 20 x 20) stands on the centre of the base's top face, at (40, 20, 10).
# - "Flag" (60 x 10 x 10) lies on the post's top face, the centre of its bottom face on the
#   centre (50, 30, 30) of that face.
# "Hinge", revolute, is a joint of "Sub": the flag turns on the post, its angle 0.
# "Weld", fixed, is a joint of the top assembly: it ties the base to the post inside "Sub".
# The references are set as properties and the joints' frames taken from them, and the assembly
# is neither recomputed nor solved after that: every part stays where it is placed here.
# Run from this directory: `freecadcmd make_nested_fcstd.py` (made with FreeCAD 1.0.0).
import os

import FreeCAD
import JointObject
from FreeCAD import Placement, Rotation

V = FreeCAD.Vector

doc = FreeCAD.newDocument("Nested")
assembly = doc.addObject("Assembly::AssemblyObject", "Assembly")
joints = assembly.newObject("Assembly::JointGroup", "Joints")
sub = assembly.newObject("Assembly::AssemblyObject", "Sub")
sub_joints = sub.newObject("Assembly::JointGroup", "SubJoints")


def box(parent, name, size, at):
    b = parent.newObject("Part::Box", name)
    b.Length, b.Width, b.Height = size
    b.Placement = Placement(V(*at), Rotation())
    return b


base = box(assembly, "Base", (100, 60, 10), (0, 0, 0))
box(sub, "Post", (20, 20, 20), (40, 20, 10))
box(sub, "Flag", (60, 10, 10), (20, 25, 30))
doc.recompute()

JointObject.GroundedJoint(joints.newObject("App::FeaturePython", "GroundedJoint"), base)


def joint(group, owner, name, kind, first, second):
    j = group.newObject("App::FeaturePython", name)
    JointObject.Joint(j, JointObject.JointTypes.index(kind))
    j.Label = name
    j.Reference1 = [owner, [first, first]]
    j.Reference2 = [owner, [second, second]]
    j.Proxy.updateJCSPlacements(j)
    return j


joint(sub_joints, sub, "Hinge", "Revolute", "Flag.Face5", "Post.Face6")
joint(joints, assembly, "Weld", "Fixed", "Base.Face6", "Sub.Post.Face5")

for name, at in (("Post", (40, 20, 10)), ("Flag", (20, 25, 30))):
    if (doc.getObject(name).Placement.Base - V(*at)).Length > 1e-9:
        raise RuntimeError(name + " moved")

doc.saveAs(os.path.join(os.path.dirname(os.path.abspath(__file__)), "nested.FCStd"))
