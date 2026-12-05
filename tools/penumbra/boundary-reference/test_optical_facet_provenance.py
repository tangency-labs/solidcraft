from dataclasses import replace
from fractions import Fraction as Q
import unittest

from boundary import Triangle, Unresolved, f32
from optical_facet_provenance import exact_f32, verify_facets


def face(primitive=0, owner=1, z=0):
    return Triangle(primitive, owner, "dielectric", ((0, 0, z), (1, 0, z), (0, 1, z)))


class FacetTests(unittest.TestCase):
    def test_exact_rounding_without_double_rounding(self):
        midpoint = 1 + Q(1, 2**24)
        just_above = midpoint + Q(1, 2**70)
        self.assertEqual(f32(just_above), 1)
        self.assertEqual(exact_f32(just_above), 1 + Q(1, 2**23))
        self.assertEqual(exact_f32(midpoint), 1)
        self.assertEqual(exact_f32(-just_above), -(1 + Q(1, 2**23)))
        self.assertEqual(exact_f32(Q(1, 2**150)), 0)
        self.assertEqual(exact_f32(Q(1, 2**150) + Q(1, 2**200)), Q(1, 2**149))

    def test_compare_keys_not_order_and_allow_cyclic_winding(self):
        a,b = face(),face(1,z=1)
        rotated = replace(a,vertices=a.vertices[1:] + a.vertices[:1])
        self.assertEqual(verify_facets([a,b],[b,rotated]), {(1,0),(1,1)})

    def test_reject_swapped_labels_missing_duplicate_and_reversed_winding(self):
        a,b = face(),face(1,z=1)
        labels_swapped = [replace(a,primitive=1),replace(b,primitive=0)]
        for retained in (labels_swapped, [a], [a,a,b],
                         [replace(a,vertices=a.vertices[::-1]),b],
                         [replace(a,material="opaque"),b]):
            with self.subTest(retained=retained), self.assertRaises(Unresolved):
                verify_facets([a,b],retained)

    def test_distinct_vertices_alias_across_body_boundary(self):
        raw = [face(z=1),face(owner=2,z=1+Q(1,2**40))]
        with self.assertRaisesRegex(Unresolved,"aliases"):
            verify_facets(raw,[face(z=1),face(owner=2,z=1)])

    def test_collapsed_facet_cannot_be_substituted(self):
        skinny = Triangle(0,1,"dielectric",((1,0,0),(1+Q(1,2**40),0,0),(1,1,0)))
        with self.assertRaisesRegex(Unresolved,"collapses"):
            verify_facets([skinny],[face()])

    def test_mapped_but_shifted_facet_is_not_an_exact_witness(self):
        self.assertEqual(verify_facets([face(z=1+Q(1,2**40))],[face(z=1)]), frozenset())
