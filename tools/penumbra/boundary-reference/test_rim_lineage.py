from fractions import Fraction as Q
import unittest

from boundary import Unresolved
from rim_lineage import align,cycle,exact_rim_identity


def fan(reverse=False,shift=0,labels=(9,4,13,28)):
    s=((0+shift,0,0),(2+shift,0,0),(2+shift,2,0),(0+shift,2,0))
    c=(1+shift,1,0)
    out=[((c,a,b),f) for a,b,f in zip(s,s[1:]+s[:1],labels,strict=True)]
    return [(t[::-1],f) for t,f in out] if reverse else out


class TrimLineageTests(unittest.TestCase):
    def test_exact_lineage_and_tiny_authorized_move(self):
        tiny=Q(1,2**40)
        a=fan()
        b=fan(True,shift=tiny)
        result=align(a,b[::-1],tiny)
        self.assertEqual(len(result),4)
        self.assertTrue(all(u[0]-v[0]==tiny and u[1:]==v[1:] for u,v in result.items()))
        with self.assertRaisesRegex(Unresolved,'motion'):
            align(a,b,tiny/2)

    def test_identical_positions_do_not_repair_wrong_authority(self):
        for labels in ((9,4,12,28),(4,9,13,28)):
            with self.assertRaisesRegex(Unresolved,'cyclic'):
                align(fan(),fan(True,labels=labels),0)

    def test_ambiguous_rotations_do_not_use_nearest_vertex(self):
        for labels in ((3,3,3,3),(3,7,3,7)):
            with self.assertRaisesRegex(Unresolved,'ambiguous'):
                align(fan(labels=labels),fan(True,labels=labels),0)

    def test_identical_directed_edges_can_certify_without_motion(self):
        labels=(3,)*4
        a,b=fan(labels=labels),fan(True,labels=labels)
        self.assertTrue(all(x==y for x,y in exact_rim_identity(a,b).items()))
        with self.assertRaisesRegex(Unresolved,'exactly identical'):
            exact_rim_identity(a,fan(True,shift=Q(1,2**70),labels=labels))
        with self.assertRaisesRegex(Unresolved,'exactly identical'):
            exact_rim_identity(a,fan(True,labels=(3,3,7,3)))

    def test_explicit_work_and_motion_bounds(self):
        with self.assertRaisesRegex(Unresolved,'budget'):
            align(fan(),fan(True),0,budget=3)
        for bad in (-1, float('nan'), float('inf')):
            with self.assertRaisesRegex(Unresolved,'motion'):
                align(fan(),fan(True),bad)

    def test_multiple_cycles_and_bad_incidence_refuse(self):
        with self.assertRaisesRegex(Unresolved,'multiple'):
            cycle(fan()+fan(shift=10))
        with self.assertRaisesRegex(Unresolved,'duplicate'):
            cycle(fan()+[fan()[0]])
        with self.assertRaisesRegex(Unresolved,'authority'):
            cycle(fan(labels=(3,None,7,7)))
