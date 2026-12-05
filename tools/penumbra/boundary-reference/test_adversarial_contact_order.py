"""Public synthetic adversarial controls; no retained private geometry."""
from fractions import Fraction as Q
import unittest

from boundary import Ray, Triangle, f32, intersection, intersection_before


def facet(slope,plane,owner):
    # z=plane+slope*x at all vertices, opposite facing for opaque support.
    xyz = ((-1,-1,plane-slope),(1,-1,plane+slope),(0,1,plane))
    return Triangle(owner-1,owner,"dielectric" if owner == 1 else "opaque",
                    xyz if owner==1 else xyz[::-1])


def rounded(tri):
    return Triangle(tri.primitive,tri.owner,tri.material,
                    tuple(tuple(f32(x) for x in p) for p in tri.vertices))


def hits(ray,facets):
    return sorted(((h.t,h.triangle.owner,h.entry) for t in facets
                   if (h:=intersection(ray,t)) is not None))


class AdversarialOrder(unittest.TestCase):
    def test_exact_packed_geometry_near_contact_with_carried_origin(self):
        for plane in (Q(1),Q(8),Q(2**16)):
            for exponent in (34,48,70,100,126):
                eps = Q(1,2**exponent)
                fs = (facet(1,plane,1),facet(-1,plane,2))
                self.assertEqual(fs,tuple(map(rounded,fs)))
                for sign in (-1,0,1):
                    for reversed_ in (False,True):
                        with self.subTest(plane=plane,exponent=exponent,sign=sign,reversed_=reversed_):
                            ordered = fs[::-1] if reversed_ else fs
                            ray = Ray.from_words((0.,0.,0.),(f32(sign*eps),0.,0.),(0.,0.,1.))
                            observed = hits(ray,ordered)
                            if sign:
                                self.assertEqual(observed[0][1:],(2,True) if sign>0 else (1,False))
                                self.assertEqual(observed[1][0]-observed[0][0],2*eps)
                                self.assertEqual(sum(intersection_before(ray,f,plane) is not None
                                                     for f in ordered),1)
                            else:
                                self.assertEqual([x[0] for x in observed],[plane,plane])
                                self.assertFalse(any(intersection_before(ray,f,plane) is not None
                                                     for f in ordered))
                            # Ordinary float arithmetic cannot establish
                            # order for all brackets; preserve the exact carry.
                            self.assertEqual([f32(h[0]) for h in observed],[f32(plane)]*2)

    def test_reference_bvh_enumeration_checks_competing_leaves(self):
        import numpy as np
        from certified_bvh import CertifiedBvh, CandidateBudgetExceeded
        from run_retained_absorber import snapshot

        sheet = lambda t: np.array(t.vertices,dtype=np.float32)
        f = facet(1,Q(1),1)
        g = facet(-1,Q(1),2)
        distractors = np.array([sheet(g)+(x,0,0) for x in (-19,-14,-9,9,14,19)],dtype=np.float32)
        for reverse in (False,True):
            layout = CertifiedBvh(*snapshot(np.array([sheet(f)]),
                                           np.concatenate(([sheet(g)],distractors)),reverse))
            inventory = layout.owned_triangles(1)+layout.owned_triangles(2)
            for exp in (34,48,70,100,126):
                for sign in (-1,0,1):
                    ray = Ray.from_words((0.,0.,0.),(f32(Q(sign,2**exp)),0.,0.),(0,0,1))
                    for end in (None,Q(1)):
                        packet = layout.enumerate(ray,end=end)
                        brute = {h.triangle.primitive for t in inventory
                                 if (h:=intersection_before(ray,t,end)) is not None}
                        self.assertTrue(brute.issubset(packet.triangles))
                        candidate = {h.triangle.primitive for t in inventory
                                     if t.primitive in packet.triangles
                                     and (h:=intersection_before(ray,t,end)) is not None}
                        self.assertEqual(candidate,brute)
            with self.assertRaises(CandidateBudgetExceeded):
                layout.enumerate(ray,max_nodes=1)

    def test_authored_gap_penetration_lost_in_packing_is_not_arithmetic(self):
        for exponent in (28,40,52,70):
            eps = Q(1,2**exponent)
            for sign in (-1,1):
                fs=(facet(0,Q(1),1),facet(0,Q(1)+sign*eps,2))
                ray=Ray((0,0,0),(0,0,1))
                exact=hits(ray,fs)
                packed=hits(ray,tuple(map(rounded,fs)))
                self.assertEqual(exact[0][1],2 if sign<0 else 1)
                self.assertEqual(exact[1][0]-exact[0][0],eps)
                self.assertEqual([x[0] for x in packed],[1,1])

    def test_carry_dropped_is_a_distinct_failure_from_hit_distance_rounding(self):
        fs=(facet(1,Q(1),1),facet(-1,Q(1),2))
        ray=Ray.from_words((0.,0.,0.),(f32(Q(1,2**70)),0.,0.),(0,0,1))
        observed=hits(ray,fs)
        flat=hits(Ray((0,0,0),(0,0,1)),fs)
        self.assertEqual(observed[0][1],2)
        self.assertLess(observed[0][0],observed[1][0])
        self.assertEqual(flat[0][0],flat[1][0])


if __name__ == "__main__":
    unittest.main()
