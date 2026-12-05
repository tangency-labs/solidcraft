from dataclasses import replace
from fractions import Fraction as Q
import unittest

from boundary import Triangle, Unresolved
from optical_authored_patch import prove_authored_patch


class AuthoredPatchTests(unittest.TestCase):
    def setUp(self):
        self.glass = Triangle(0, 1, "dielectric", ((0,0,1),(4,0,1),(0,4,1)))
        self.opaque = Triangle(3, 2, "opaque", ((1,1,1),(1,3,1),(3,1,1)))

    def verify(self, opaque=None, packed=None):
        source = [self.glass, self.opaque if opaque is None else opaque]
        return prove_authored_patch(source, source[::-1] if packed is None else packed,
                                    (1, 0), (2, 3))

    def test_partial_polygon_exact_area(self):
        self.assertEqual(self.verify(), 4)
        offsets = ((1,0,1),(1,5,1),(6,0,1))
        self.assertEqual(self.verify(replace(self.opaque, vertices=offsets)), 9)

    def test_oblique_plane(self):
        stretch = lambda tri: replace(tri, vertices=tuple((x,y,1+x+y) for x,y,_ in tri.vertices))
        source = [stretch(self.glass), stretch(self.opaque)]
        self.assertEqual(prove_authored_patch(source[::-1], source, (1,0), (2,3)), 4)

    def test_no_invented_contact_at_edge_point_or_disjoint(self):
        vsets = (((2,2,1),(0,4,1),(4,4,1)),
                 ((4,0,1),(4,1,1),(5,0,1)),
                 ((5,0,1),(5,1,1),(6,0,1)))
        for v in vsets:
            with self.subTest(v=v), self.assertRaisesRegex(Unresolved,"positive-area"):
                self.verify(replace(self.opaque,vertices=v))

    def test_same_winding_and_crossing_planes_refuse(self):
        for v in (self.opaque.vertices[::-1], ((1,1,0),(1,3,2),(3,1,1))):
            with self.subTest(v=v), self.assertRaisesRegex(Unresolved,"opposite facing"):
                self.verify(replace(self.opaque,vertices=v))

    def test_rounded_near_face_cannot_create_authored_contact(self):
        offset = Q(1,2**45)
        for sign in (-1,1):
            shifted = replace(self.opaque,vertices=tuple((x,y,z+sign*offset)
                                                          for x,y,z in self.opaque.vertices))
            with self.assertRaisesRegex(Unresolved,"missing or moved"):
                self.verify(shifted, [self.glass, self.opaque])

    def test_wrong_owner_and_stale_facet_keys_refuse(self):
        with self.assertRaisesRegex(Unresolved,"missing or moved"):
            prove_authored_patch([self.glass,self.opaque],[self.glass,self.opaque],
                                 (1,0),(2,2))
        with self.assertRaisesRegex(Unresolved,"distinct"):
            a = replace(self.opaque, owner=1)
            prove_authored_patch([self.glass,a],[self.glass,a],(1,0),(1,3))
