import unittest
from fractions import Fraction as Q

from boundary import Unresolved
from optical_overlap_contract import OverlapCheck, compare_source_and_packed
from test_box_contact import mesh


class PackingContactTests(unittest.TestCase):
    def setUp(self):
        self.glass = mesh((0, 0, 0), (1, 1, 1))

    def check(self, lo, hi, want):
        opaque = mesh(lo, hi, owner=2, material="opaque")
        for a, b in ((self.glass, opaque), (opaque, self.glass),
                     (self.glass[::-1], opaque[::-1])):
            self.assertEqual(compare_source_and_packed(a, b, "fixture"), want)

    def test_rounding_does_not_turn_source_gap_into_a_bond(self):
        self.check((1+Q(1, 2**40), 0, 0), (2, 1, 1),
                   OverlapCheck("disjoint", "face-touch"))

    def test_rounding_does_not_turn_source_penetration_into_a_bond(self):
        self.check((1-Q(1, 2**40), 0, 0), (2, 1, 1),
                   OverlapCheck("volume-overlap", "face-touch"))

    def test_exact_packed_contact_and_crossing_have_distinct_classes(self):
        self.check((1, 0, 0), (2, 1, 1), OverlapCheck("face-touch", "face-touch"))
        self.check((Q(7, 8), 0, 0), (2, 1, 1),
                   OverlapCheck("volume-overlap", "volume-overlap"))

    def test_invalid_source_and_degenerate_after_packing_fail_closed(self):
        with self.assertRaises(Unresolved):
            compare_source_and_packed(self.glass[:-1], self.glass, "fixture")
        self.check((1, 0, 0), (1+Q(1, 2**40), 1, 1),
                   OverlapCheck("face-touch", None))
