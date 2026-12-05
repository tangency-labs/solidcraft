#!/usr/bin/env python3
"""CPU reference for CAD-face-local convex edge wear in millimetres."""
from collections import defaultdict
from dataclasses import dataclass
import argparse
import math
import unittest


def sub(a,b):
    return tuple(x-y for x,y in zip(a,b,strict=True))


def mul(a,b):
    return tuple(x*b for x in a)


def dot(a,b):
    return sum(x*y for x,y in zip(a,b,strict=True))


def cross(a,b):
    return (a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0])


def unit(a):
    d=math.hypot(*a)
    if not math.isfinite(d) or d<=1e-14:
        raise ValueError("degenerate polygon edge or triangle")
    return mul(a,1/d)


def vec(a):
    if len(a)!=3 or not all(math.isfinite(x) for x in a):
        raise ValueError("expected finite XYZ in millimetres")
    return tuple(a)


@dataclass(frozen=True)
class WearEdge:
    vertices: tuple
    sides: tuple
    angle_radians: float
    occurrence: int


def classify(points, triangles, face_ids, min_angle_degrees=12., *, occurrence=0):
    """Only trust paired edges in one indexed, outward-oriented CAD occurrence.

    Open boundary edges are explicitly ignored because their corner sign is
    unknown. Non-manifold and same-direction pairs fail closed. Triangles that
    share CAD face ID do not create wear along a tessellation diagonal.
    Outward orientation of the entire mesh must come from the CAD extractor;
    consistent local winding cannot prove that a shell is oriented outward.
    """
    if not math.isfinite(min_angle_degrees) or not 0 < min_angle_degrees < 180:
        raise ValueError("minimum convex angle must be inside (0,180)")
    if type(occurrence) is not int or occurrence<0:
        raise ValueError("expected nonnegative stable occurrence ID")
    p=tuple(map(vec,points))
    uses=defaultdict(list)
    for tri,face in zip(triangles,face_ids,strict=True):
        if len(tri)!=3 or len(set(tri))!=3 or not all(isinstance(i,int) and 0<=i<len(p) for i in tri):
            raise ValueError("invalid indexed triangle")
        if not isinstance(face,int) or face < 0:
            raise ValueError("expected nonnegative stable CAD face ID")
        a,b,c=tri
        n=unit(cross(sub(p[b],p[a]),sub(p[c],p[a])))
        for i,j in ((a,b),(b,c),(c,a)):
            uses[min(i,j),max(i,j)].append((i,j,face,n))
    result=[]
    for edge,data in sorted(uses.items()):
        if len(data)==1:
            continue
        if len(data)!=2:
            raise ValueError("non-manifold edge has more than two incident triangles")
        a,b,fa,na=data[0]
        c,d,fb,nb=data[1]
        if (a,b)!=(d,c):
            raise ValueError("paired triangles use inconsistent winding")
        if fa==fb:
            continue
        tangent=unit(sub(p[b],p[a]))
        s=dot(tangent,cross(na,nb))
        c=dot(na,nb)
        if abs(s)<1e-12 and c < 0:
            raise ValueError("antiparallel face pair has indeterminate corner sign")
        angle=math.atan2(s,c)
        if angle>=math.radians(min_angle_degrees):
            result.append(WearEdge((p[edge[0]],p[edge[1]]),tuple(sorted((fa,fb))),angle,occurrence))
    return tuple(result)


def wear_mask(edges, face_id, point_mm, width_mm, *, occurrence=0):
    if not math.isfinite(width_mm) or width_mm<=0:
        raise ValueError("wear width must be positive finite millimetres")
    p=vec(point_mm)
    amount=0.
    for edge in edges:
        if edge.occurrence!=occurrence or face_id not in edge.sides:
            continue
        a,b=edge.vertices
        ab=sub(b,a)
        f=min(1.,max(0.,dot(sub(p,a),ab)/dot(ab,ab)))
        d=math.hypot(*sub(sub(p,a),mul(ab,f)))
        if d<width_mm:
            t=1-d/width_mm
            amount=max(amount,t*t*(3-2*t))
    return amount


P=((0.,0.,0.),(1.,0.,0.),(1.,1.,0.),(0.,1.,0.),(1.,0.,-1.),(1.,1.,-1.))
T=((0,1,2),(0,2,3),(2,1,4),(2,4,5))


class Tests(unittest.TestCase):
    def test_convex_coupon_only_owns_true_boundary(self):
        edges=classify(P,T,[11,11,22,22])
        self.assertEqual(len(edges),1)
        self.assertEqual(edges[0].sides,(11,22))
        self.assertAlmostEqual(edges[0].angle_radians,math.pi/2)
        self.assertEqual(classify(P,list(reversed(T)),[22,22,11,11]),edges)

    def test_concave_joint_and_coplanar_split_have_no_wear(self):
        p=P[:4]+((1.,0.,1.),(1.,1.,1.))
        self.assertFalse(classify(p,T,[11,11,22,22]))
        self.assertFalse(classify(P,T,[11,11,22,22],min_angle_degrees=100))
        self.assertFalse(classify(P,T[:2],[101,102]))

    def test_mm_width_coverage_and_no_bleed_between_occurrences(self):
        e=classify(P,T,[11,11,22,22])
        self.assertEqual(wear_mask(e,11,(1.,.5,0.),.5),1.)
        self.assertEqual(wear_mask(e,11,(.75,.5,0.),.5),.5)
        self.assertEqual(wear_mask(e,11,(.5,.5,0.),.5),0.)
        self.assertEqual(wear_mask(e,999,(1.,.5,0.),.5),0.)
        self.assertEqual(wear_mask(e,11,(1.,1.6,0.),.5),0.)
        q=tuple(tuple(x*25.4 for x in v) for v in P)
        en=classify(q,T,[11,11,22,22])
        self.assertAlmostEqual(wear_mask(en,11,(.75*25.4,.5*25.4,0.),.5*25.4),.5)

    def test_repeated_cad_face_ids_do_not_cross_instances(self):
        edges=classify(P,T,[11,11,22,22],occurrence=42)
        self.assertEqual(wear_mask(edges,11,(1.,.5,0.),.5,occurrence=43),0.)
        self.assertEqual(wear_mask(edges,11,(1.,.5,0.),.5,occurrence=42),1.)

    def test_ambiguous_mesh_and_bad_width_fail_closed(self):
        with self.assertRaisesRegex(ValueError,"winding"):
            classify(P,T[:2]+((1,2,4),),[11,11,22])
        with self.assertRaisesRegex(ValueError,"non-manifold"):
            classify(P,T[:2]+(T[2],T[2]),[11,11,22,33])
        with self.assertRaisesRegex(ValueError,"positive"):
            wear_mask([],11,(1.,.5,0.),float("nan"))


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test",action="store_true",required=True)
    parser.parse_args()
    return int(not unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(Tests)).wasSuccessful())


if __name__=="__main__":
    raise SystemExit(main())
