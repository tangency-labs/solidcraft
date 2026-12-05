from dataclasses import replace
from fractions import Fraction as Q
import random
import unittest

from boundary import Ray,Triangle,Unresolved
from closed_carrier_path import Bounce,Carrier,Scene,audit


def cube(owner, low, high, *, reverse=False, rotation=None):
    records=[]
    for axis in range(3):
        i,j=(axis+1)%3,(axis+2)%3
        for plus in (False,True):
            corners=[]
            for u,v in ((0,0),(1,0),(1,1),(0,1)):
                p=[0]*3
                p[axis]=(high if plus else low)[axis]
                p[i]=(high if u else low)[i]
                p[j]=(high if v else low)[j]
                if rotation is not None:
                    p=rotation(p)
                corners.append(tuple(p))
            a,b,c,d=corners
            faces=((a,b,c),(a,c,d))
            if plus==reverse: faces=tuple(f[::-1] for f in faces)
            for verts in faces:
                records.append(Triangle(owner*100+len(records),owner,"opaque",verts))
    return records


F=Q(1,2**35)
FACE1=Carrier(1,cube(1,(0,0,0),(1,1,1)))
FACE2=Carrier(2,cube(2,(-3,0,0),(-2,1,1)))
CAMERA=Ray((-1,Q(1,4),Q(1,2)),(1,0,0))
SCENE=Scene("camera-frame-v1",(FACE1,FACE2))
FIRST=SCENE.first(CAMERA)
BASE=Ray(FIRST.point,(-1,0,0))
SECOND=SCENE.first(BASE,FIRST)
NEXT=Ray(SECOND.point,(1,0,0))
GOOD=(Bounce(0,FIRST.primitives,CAMERA,BASE),Bounce(1,SECOND.primitives,BASE,NEXT))


def run(records=GOOD,scene=SCENE,camera=CAMERA):
    return audit(scene,revision=scene.revision,camera_ray=camera,records=records)


class ClosedCarrierPathTests(unittest.TestCase):
    def test_exact_membership_and_front_hit(self):
        for x,side in ((-F,"outside"),(0,"boundary"),(F,"inside"),(1,"boundary"),(1+F,"outside")):
            self.assertEqual(FACE1.locate((x,Q(3,8),Q(1,2))),side)
        self.assertEqual(FIRST.owner,1)
        self.assertEqual(FIRST.point,(0,Q(1,4),Q(1,2)))
        self.assertEqual(SECOND.owner,2)

    def test_camera_prefix_and_rewind_retains_exact_predecessor(self):
        r=run()
        self.assertTrue(r.passed)
        self.assertEqual(r.checked,2)
        self.assertEqual(r.replay_from,NEXT)
        wanted=SECOND.point
        wrong=Ray((wanted[0]-F,*wanted[1:]),(-1,0,0))
        result=run((GOOD[0],replace(GOOD[1],outgoing=wrong),
                    Bounce(2,FIRST.primitives,NEXT,BASE)))
        self.assertFalse(result.passed)
        self.assertEqual(result.checked,1)
        self.assertEqual(result.failure_bounce,1)
        self.assertEqual(result.replay_from,BASE)
        self.assertEqual(result.previous,FIRST)
        self.assertIn("recorded outgoing direction is not strictly outward",result.reasons)
        self.assertIn("recorded outgoing origin inside opaque carrier",result.reasons)

    def test_packed_origin_wrong_side_independent_of_direction(self):
        point=FIRST.point
        rows=(
            (Ray((point[0]+F,*point[1:]),(-1,0,0)),"recorded outgoing origin inside opaque carrier"),
            (Ray(point,(1,0,0)),"recorded outgoing direction is not strictly outward"),
            (Ray(point,(0,1,0)),"recorded outgoing direction is not strictly outward"),
            (Ray((point[0]-F,*point[1:]),(-1,0,0)),"recorded outgoing origin differs from the exact boundary anchor"),
        )
        for ray,fault in rows:
            r=run((replace(GOOD[0],outgoing=ray),))
            self.assertEqual(r.failure_bounce,0)
            self.assertEqual(r.replay_from,CAMERA)
            self.assertIsNone(r.previous)
            self.assertIn(fault,r.reasons)

    def test_recorded_incoming_carried_into_opaque(self):
        inc=Ray((F,Q(1,4),Q(1,2)),(1,0,0))
        r=run((replace(GOOD[0],incoming=inc),))
        self.assertEqual(r.failure_bounce,0)
        self.assertIn("recorded incoming origin inside opaque carrier",r.reasons)
        with self.assertRaisesRegex(Unresolved,"incident origin inside"):
            SCENE.first(inc)

    def test_close_distinct_other_carrier_not_skipped(self):
        other=Carrier(3,cube(3,(-F,0,0),(0,1,1)))
        # First boundary lies on the independent object's front, not the
        # retained target opaque face. A guessed optical tie is not needed.
        scene=Scene(SCENE.revision,(FACE1,FACE2,other))
        self.assertEqual(scene.first(CAMERA).owner,3)
        r=run((GOOD[0],),scene)
        self.assertIn("recorded primitive set differs from globally first boundary",r.reasons)

    def test_oriented_diagonal_vs_ambiguous_corner(self):
        seam=Ray((-1,Q(1,2),Q(1,2)),(1,0,0))
        event=SCENE.first(seam)
        self.assertEqual(len(event.primitives),2)
        on=Ray(event.point,(-1,0,0))
        self.assertTrue(run((Bounce(0,event.primitives,seam,on),),camera=seam).passed)
        wrong=run((Bounce(0,event.primitives[:1],seam,on),),camera=seam)
        self.assertFalse(wrong.passed)
        with self.assertRaises(Unresolved):
            SCENE.first(Ray((-1,-1,Q(1,2)),(1,1,0)))

    def test_zero_on_other_closed_carrier_is_not_owned(self):
        touching=Carrier(3,cube(3,(-1,0,0),(0,1,1)))
        scene=Scene(SCENE.revision,(FACE1,FACE2,touching))
        with self.assertRaisesRegex(Unresolved,"unauthorized zero"):
            scene.first(BASE,FIRST)

    def test_invalid_certificates_and_records_never_resync(self):
        with self.assertRaisesRegex(Unresolved,"open"):
            Carrier(1,FACE1.facets[:-1])
        with self.assertRaisesRegex(Unresolved,"positive outward"):
            Carrier(1,cube(1,(0,0,0),(1,1,1),reverse=True))
        with self.assertRaisesRegex(Unresolved,"shell components"):
            Carrier(1,FACE1.facets+tuple(replace(t,owner=1) for t in FACE2.facets))
        with self.assertRaisesRegex(Unresolved,"stale"):
            audit(SCENE,revision="wrong",camera_ray=CAMERA,records=GOOD)
        r=run((GOOD[0],replace(GOOD[1],ordinal=3),GOOD[1]))
        self.assertEqual((r.failure_bounce,r.replay_from),(1,BASE))

    def test_exact_rotation_refuses_inward_ordinal_and_translated_origin(self):
        def rot(p):
            x,y,z=p
            return Q(3,5)*x-Q(4,5)*y+2**20,Q(4,5)*x+Q(3,5)*y-2**18,z
        box=Carrier(4,cube(4,(0,0,0),(1,1,1),rotation=rot))
        scene=Scene("rotation",(box,))
        origin=rot((-1,Q(1,5),Q(1,7)))
        inc=Ray(origin,(Q(3,5),Q(4,5),0))
        contact=scene.first(inc)
        out=Ray(contact.point,(-Q(3,5),-Q(4,5),0))
        self.assertTrue(run((Bounce(0,contact.primitives,inc,out),),scene,inc).passed)
        bad=Ray(tuple(p+F*d for p,d in zip(contact.point,inc.direction)),inc.direction)
        r=run((Bounce(0,contact.primitives,inc,bad),),scene,inc)
        self.assertEqual(len(r.reasons),3)
        self.assertIn("recorded outgoing origin inside opaque carrier",r.reasons)

    def test_replay_predecessor_requires_exact_zero_membership_and_revision(self):
        for event,reason in (
            (replace(FIRST,revision="old"),"stale previous"),
            (replace(FIRST,primitives=(1,)),"unconsumed zero"),
            (replace(FIRST,primitives=FIRST.primitives+(999,)),"lost an exact zero"),
            (replace(FIRST,normal=(1,0,0)),"not strictly outward"),
        ):
            with self.assertRaisesRegex(Unresolved,reason):
                SCENE.first(BASE,event)
        self.assertEqual(run(iter(GOOD)).checked,2)

    def test_seeded_short_envelopes_in_both_scene_orders(self):
        rng=random.Random(4084)
        for d in ((1,0,0),(-1,0,0)):
            for _ in range(12):
                # Disjoint rational numerators avoid diagonal hits.
                y,z=Q(rng.randrange(1,48),49),Q(rng.randrange(1,52),53)
                ray=Ray((-1,y,z),d)
                f=SCENE.first(ray)
                s=Scene(SCENE.revision,SCENE.carriers[::-1])
                self.assertEqual(s.first(ray),f)
                r=Ray(f.point,tuple(-v for v in d))
                self.assertTrue(run((Bounce(0,f.primitives,ray,r),),s,ray).passed)


if __name__=="__main__":
    unittest.main()
