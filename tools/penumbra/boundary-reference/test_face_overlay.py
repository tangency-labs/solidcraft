from collections import Counter
from fractions import Fraction as Q
import random
import unittest

from boundary import Unresolved
from face_overlay import area2, certify, chart, edges, partition, project


def p(x,y):
    # Oblique support: z = 2*x-y.
    return (Q(x),Q(y),Q(2*x-y))


A,B,C,D=map(lambda v:p(*v),((0,0),(2,0),(2,2),(0,2)))
L=((A,B,C),(A,C,D))
R=((A,D,B),(B,D,C))


class FaceOverlayTest(unittest.TestCase):
    def test_different_diagonals_give_one_closed_internal_overlay(self):
        ans=certify(L,R)
        self.assertEqual(ans,certify(L[::-1],R[::-1]))
        self.assertTrue(any(p(1,1) in f for f in ans.facets))
        self.assertGreater(len(ans.facets),4)
        counts=Counter(e for t in ans.facets for e in edges(t))
        self.assertTrue(all(n==1 for n in counts.values()))
        outer=[(a,b) for a,b in counts if (b,a) not in counts]
        self.assertEqual(set(outer),set(edges((A,B,C,D))))
        chart_l=project(chart(L[0]),L,1)
        self.assertEqual(ans.area2,sum(map(area2,chart_l)))

    def test_subdivision_t_junction_has_no_internal_open_edge(self):
        e=p(1,1)
        r=((A,D,e),(e,D,C),(A,e,B),(e,C,B))
        ans=certify(L,r)
        counts=Counter(e for t in ans.facets for e in edges(t))
        outer=[(a,b) for a,b in counts if (b,a) not in counts]
        self.assertEqual(set(outer),set(edges((A,B,C,D))))

    def test_identical_area_is_not_equivalent_footprint(self):
        r=tuple(tuple(p(x+1,y) for x,y,_ in t) for t in R)
        with self.assertRaisesRegex(Unresolved,'different'):
            certify(L,r)

    def test_partial_contact_once_with_two_independent_remainders(self):
        r=tuple(tuple(p(x+1,y+1) for x,y,_ in t) for t in R)
        out=partition(L,r)
        self.assertEqual(out,partition(L[::-1],r[::-1]))
        self.assertEqual(out.common.area2,4)
        self.assertTrue(out.left_only and out.right_only)
        def boundary(facets):
            e=Counter(e for t in facets for e in edges(t))
            self.assertTrue(all(n==1 for n in e.values()))
            return [x for x in e if x[::-1] not in e]
        for outer in (boundary(out.common.facets+out.left_only),
                      boundary(tuple(t[::-1] for t in out.common.facets)+out.right_only)):
            self.assertEqual(len({a for a,b in outer}),len(outer))
            self.assertEqual({a for a,b in outer},{b for a,b in outer})
        with self.assertRaisesRegex(Unresolved,'budget'):
            partition(L,r,cell_budget=1)

    def test_partial_exact_area_on_100_translated_grids(self):
        rng=random.Random(632)
        for _ in range(100):
            dx,dy=(Q(rng.randrange(-99,100),50) for k in range(2))
            r=tuple(tuple(p(x+dx,y+dy) for x,y,_ in t) for t in R)
            result=partition(L,r)
            self.assertEqual(result.common.area2,4*(2-abs(dx))*(2-abs(dy)))
            self.assertEqual(result,partition([t[1:]+t[:1] for t in reversed(L)],
                                              [t[2:]+t[:2] for t in reversed(r)]))

    def test_exact_plane_ownership_is_not_a_tolerance(self):
        eps=Q(1,2**60)
        r=tuple(tuple((x,y,z+eps) for x,y,z in t) for t in R)
        with self.assertRaisesRegex(Unresolved,'support plane'):
            certify(L,r)

    def test_duplicates_winding_holes_touch_and_budget_refuse(self):
        for r in (R[:1],R+(R[0],),tuple(t[::-1] for t in R),()):
            with self.assertRaises(Unresolved):
                certify(L,r)
        r=tuple(tuple(p(x+2,y) for x,y,_ in t) for t in R)
        with self.assertRaises(Unresolved):
            certify(L,r)
        with self.assertRaises(Unresolved):
            certify(L,R,budget=1)

    def test_exact_interior_fans_and_order(self):
        rng=random.Random(631)
        for _ in range(125):
            xy=[Q(rng.randrange(1,100),50) for k in range(2)]
            u=p(*xy)
            r=[(b,a,u) for a,b in edges((A,B,C,D))]
            ans=certify(L,r)
            rng.shuffle(r)
            self.assertEqual(ans,certify(L,r))
            self.assertEqual(ans.area2,16)


if __name__=='__main__':
    unittest.main()
