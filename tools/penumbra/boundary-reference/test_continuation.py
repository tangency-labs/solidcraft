from dataclasses import replace
from fractions import Fraction as Q
import random
import unittest
from boundary import Ray,Triangle,Unresolved,classify,intersection
from continuation import Continuation,OriginWords
from test_boundary import plane

class AnchoredTests(unittest.TestCase):
    def setUp(self):
        self.inside=Q(1,2**45)
        # Non-dyadic local point and a path still wholly inside the closure.
        self.incident=Ray((-40000,Q(1,3),Q(1,7)),(1,0,0))
        self.entry=plane(0)
        self.exit=plane(self.inside,id=2,entry=False)
        self.ev=classify(self.incident,[intersection(self.incident,self.entry)])
        self.rev=('mesh-v2','camera-v3')
        self.co=Continuation.from_hit(self.incident,self.ev,(1,0,0),'transmit',self.rev)

    def test_nondyadic_words_proven(self):
        self.assertIsNotNone(self.co.words)
        self.assertTrue(any(x>0 for x in self.co.words.radius))
        for (lo,hi),p in zip(self.co.words.enclose(),self.ev.point):
            self.assertLessEqual(lo,p)
            self.assertGreaterEqual(hi,p)
        self.assertEqual(self.co.ray.origin,self.ev.point)

    def test_true_close_exit_and_reversed_enumeration(self):
        for i in ([self.entry,self.exit],[self.exit,self.entry]):
            event=self.co.first_event(i,self.rev)
            self.assertEqual(event.kind,'glass-exit')
            self.assertEqual(event.hits[0].t,self.inside)

    def test_unrecorded_coplanar_same_owner_not_consumed(self):
        other=plane(0,id=8)
        with self.assertRaisesRegex(Unresolved,'unconsumed'):
            self.co.first_event([self.entry,other,self.exit],self.rev)

    def test_distinct_zero_interface_not_consumed(self):
        other=plane(0,id=8,owner=5)
        with self.assertRaisesRegex(Unresolved,'unconsumed'):
            self.co.first_event([self.entry,other,self.exit],self.rev)

    def test_lost_stale_and_duplicate_inventory_fail(self):
        with self.assertRaisesRegex(Unresolved,'lost'):
            self.co.first_event([self.exit],self.rev)
        with self.assertRaisesRegex(Unresolved,'stale'):
            self.co.first_event([self.entry,self.exit],('mesh-v3','camera-v3'))
        with self.assertRaisesRegex(Unresolved,'changed'):
            self.co.first_event([self.exit,plane(1)],self.rev)
        with self.assertRaisesRegex(Unresolved,'duplicate'):
            self.co.first_event([self.entry,self.exit,self.exit],self.rev)

    def test_reflection_retains_incident_medium(self):
        inside=Ray((Q(1,2),Q(1,3),Q(1,7)),(1,0,0))
        exit=plane(1,id=2,entry=False)
        hit=intersection(inside,exit)
        event=classify(inside,[hit],occupied=1)
        continuation=Continuation.from_hit(inside,event,(-1,0,0),'reflect',self.rev)
        self.assertEqual(continuation.medium,1)
        first=continuation.first_event([exit,self.entry],self.rev)
        self.assertEqual(first.kind,'glass-exit')
        self.assertEqual(first.hits[0].t,1)

    def test_bonded_reflection_consumes_the_certified_pair(self):
        g=plane(1,id=2,entry=False,bond=19)
        m=plane(1,id=3,owner=2,kind='opaque',bond=19)
        inside=Ray((Q(1,2),Q(1,3),Q(1,7)),(1,0,0))
        authority=frozenset({(19,frozenset({(1,'dielectric'),(2,'opaque')}))})
        ev=classify(inside,[intersection(inside,t) for t in (g,m)],occupied=1,certified_bonds=authority)
        ray=Continuation.from_hit(inside,ev,(-1,0,0),'reflect',self.rev)
        self.assertEqual(ray.first_event([m,self.entry,g],self.rev,authority).kind,'glass-exit')
        with self.assertRaisesRegex(Unresolved,'transmission'):
            Continuation.from_hit(inside,ev,(1,0,0),'transmit',self.rev)

    def test_recorded_welded_seam_consumes_both_facets(self):
        a,b=self.entry,Triangle(9,1,'dielectric',((0,2,2),(0,2,0),(0,0,2)))
        inc=Ray((-5,1,1),(1,0,0))
        welded=classify(inc,[intersection(inc,t) for t in (b,a)])
        ray=Continuation.from_hit(inc,welded,(1,0,0),'transmit',self.rev)
        self.assertEqual(ray.first_event([self.exit,b,a],self.rev).hits[0].t,self.inside)

    def test_rounded_forged_and_ambiguous_origins_fail(self):
        for direction in [(-1,0,0),(0,0,1)]:
            with self.assertRaisesRegex(Unresolved,'boundary side'):
                Continuation.from_hit(self.incident,self.ev,direction,'transmit',self.rev)
        fake=replace(self.ev,point=(Q(1,2**45),*self.ev.point[1:]))
        with self.assertRaisesRegex(Unresolved,'incident ray'):
            Continuation.from_hit(self.incident,fake,(1,0,0),'transmit',self.rev)

    def test_direct_retained_base_does_not_round_away_low_word(self):
        tiny=2.**-100
        w=OriginWords((32768.,0.,0.),(0.,0.,0.),(tiny,0.,0.),(0.,0.,0.))
        self.assertEqual(w.enclose()[0],(Q(32768)+Q(tiny),)*2)
        with self.assertRaisesRegex(ValueError,'binary32'):
            OriginWords(w.base,(Q(1,3),0,0),w.lo,w.radius)
        with self.assertRaisesRegex(ValueError,'negative'):
            OriginWords(w.base,w.hi,w.lo,(-tiny,0,0))

    def test_subnormal_radius_and_large_coordinate_rebasing(self):
        s=Q(1,2**160)
        # Split zeros still enclose a tiny finite positive residual.
        exact=(Q(32768)+s,-s,Q(1,3))
        words=OriginWords.from_point((32768,0,0),exact)
        self.assertEqual(words.radius[0],2.**-149)
        self.assertEqual(words.radius[1],2.**-149)
        for (lo,hi),p in zip(words.enclose(),exact): self.assertTrue(lo<=p<=hi)

    def test_1000_certified_aabb_no_false_negative_in_both_ray_orientations(self):
        rng=random.Random(2369)
        for _ in range(1000):
            p=tuple(Q(rng.randint(-40000,40000),rng.randint(2,31)) for _ in range(3))
            base=tuple(round(x) for x in p)
            d=tuple(Q(rng.randint(-3,3),256) for _ in p)
            if not any(d): d=(1,0,0)
            q=Ray(p,d).at(Q(rng.randint(0,512),13))
            words=OriginWords.from_point(base,p)
            self.assertTrue(words.may_hit_box(d,q,q))
        box=((5,6,7),(6,7,8))
        off=OriginWords.from_point((0,0,0),(0,0,0))
        self.assertFalse(off.may_hit_box((1,0,0),*box))
        self.assertFalse(off.may_hit_box((-1,-1,-1),*box))
        self.assertTrue(off.may_hit_box((5,6,7),*box))

if __name__=='__main__': unittest.main()
