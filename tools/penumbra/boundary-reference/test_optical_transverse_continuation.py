from dataclasses import replace
from fractions import Fraction as Q
import unittest

from boundary import Ray, Unresolved
from optical_transverse_continuation import first_transverse_leg
from test_box_contact import mesh


class TransverseTests(unittest.TestCase):
    def setUp(self):
        self.glass = mesh((0,0,0), (4,4,4))
        self.opaque = [replace(t,primitive=t.primitive+12) for t in
                       mesh((2,1,1),(6,3,3),2,"opaque")]

    def leg(self, y=2, z=Q(5,2), outgoing=(1,0,0), inventory=None, origin_x=-1):
        scene = self.glass + self.opaque if inventory is None else inventory
        return first_transverse_leg(scene, "synthetic-v1", Ray((origin_x,y,z),(1,0,0)),
                                    outgoing, 1, 2)

    def test_support_first_retains_glass_on_reflection(self):
        leg = self.leg()
        self.assertEqual((leg.kind, leg.owner, leg.distance_parameter,
                          leg.medium_before, leg.medium_after_reflection),
                         ("opaque-in-glass",2,2,1,1))
        self.assertEqual(leg,self.leg(inventory=(self.glass+self.opaque)[::-1]))

    def test_open_air_beyond_true_glass_exit_is_not_support_hit(self):
        leg = self.leg(y=Q(1,2))
        self.assertEqual((leg.kind,leg.distance_parameter),("glass-exit",4))

    def test_disagreeing_outgoing_side_and_inside_origin_refuse(self):
        with self.assertRaisesRegex(Unresolved,"boundary side"):
            self.leg(outgoing=(-1,0,0))
        with self.assertRaisesRegex(Unresolved,"incident origin"):
            self.leg(origin_x=1)

    def test_exact_tie_does_not_invent_contact_owner(self):
        # Ray reaches y=1 at x=4, meets the transverse side of support
        # at the exact glass exit. Both surfaces remain in the inventory.
        with self.assertRaisesRegex(Unresolved,"tied"):
            self.leg(y=Q(1,2),outgoing=(1,Q(1,8),0))

    def test_narrow_exact_order_is_preserved_in_both_directions(self):
        eps = Q(1,2**70)
        for t, kind in ((4-eps,"opaque-in-glass"),(4+eps,"glass-exit")):
            with self.subTest(t=t):
                leg = self.leg(y=Q(1,2),outgoing=(1,Q(1,2)/t,0))
                self.assertEqual((leg.kind,leg.distance_parameter),(kind,min(t,4)))

    def test_edge_or_coplanarity_do_not_invent_contact(self):
        with self.assertRaisesRegex(Unresolved,"coplanar"):
            self.leg(y=1)

    def test_missing_or_duplicate_triangles_refuse(self):
        for inventory in (self.glass+self.opaque[:-1],self.glass+self.opaque+[self.glass[0]]):
            with self.subTest(n=len(inventory)), self.assertRaises(Unresolved):
                self.leg(inventory=inventory)
