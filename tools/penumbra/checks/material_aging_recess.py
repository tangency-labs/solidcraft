#!/usr/bin/env python3
"""Signed CAD recess dirt CPU oracle, not ambient occlusion or a production BSDF."""
import math
import sys
import unittest

from material_aging_edges import classify, wear_mask, P, T


def build_recesses(occurrences, min_angle_degrees=12.):
    """Build per-occurrence recesses from welded outward-CCW triangles.

    Face IDs may repeat on separate instances: a mask query always needs both
    occurrence and face IDs, with XYZ in that occurrence's local mm frame.
    Global flip reverses the signed dihedral, so the existing convex classifier
    now selects concave edges in the original outward orientation.
    """
    if not math.isfinite(min_angle_degrees) or not 0 < min_angle_degrees < 180:
        raise ValueError("minimum angle outside (0,180)")
    result = {}
    for occurrence, points, triangles, faces in occurrences:
        if type(occurrence) is not int or occurrence < 0 or occurrence in result:
            raise ValueError("occurrence IDs must be unique nonnegative integers")
        inverted = ((a, c, b) for a, b, c in triangles)
        result[occurrence] = classify(points, inverted, faces, min_angle_degrees,
                                      occurrence=occurrence)
    return result


def recess_mask(recesses, occurrence, face, point_mm, radius_mm):
    if type(occurrence) is not int or occurrence not in recesses:
        raise ValueError("unknown occurrence")
    if type(face) is not int or face < 0:
        raise ValueError("invalid face ID")
    return wear_mask(recesses[occurrence], face, point_mm, radius_mm,
                     occurrence=occurrence)


class Tests(unittest.TestCase):
    def setUp(self):
        self.concave = P[:4] + ((1., 0., 1.), (1., 1., 1.))
        self.occ = [(5, self.concave, T, [10, 10, 20, 20]),
                    (6, P, T, [10, 10, 20, 20])]
        self.recesses = build_recesses(self.occ)

    def test_signed_concavity_not_convexity(self):
        self.assertEqual(len(self.recesses[5]), 1)
        self.assertAlmostEqual(self.recesses[5][0].angle_radians, math.pi / 2)
        self.assertEqual(self.recesses[6], ())
        self.assertEqual(build_recesses(self.occ, 100.)[5], ())

    def test_identical_face_ids_do_not_bleed_across_occurrences(self):
        p = (.75, .5, 0.)
        self.assertEqual(recess_mask(self.recesses, 5, 10, p, .5), .5)
        self.assertEqual(recess_mask(self.recesses, 6, 10, p, .5), 0.)
        self.assertEqual(recess_mask(self.recesses, 5, 99, p, .5), 0.)
        with self.assertRaisesRegex(ValueError, "unknown occurrence"):
            recess_mask(self.recesses, 9, 10, p, .5)

    def test_occurrence_stamp_and_triangle_arity_are_authoritative(self):
        stale = {6: self.recesses[5]}
        self.assertEqual(recess_mask(stale, 6, 10, (1., .5, 0.), .5), 0.)
        with self.assertRaises(ValueError):
            build_recesses([(5, self.concave, [(0, 1, 2, 3)], [10])])

    def test_tessellation_and_open_boundary_no_fake_dirt(self):
        self.assertEqual(build_recesses([(5, self.concave, T[:2], [10, 10])])[5], ())
        self.assertEqual(build_recesses([(5, self.concave, T, [10]*4)])[5], ())
        self.assertEqual(recess_mask(self.recesses, 5, 10, (.5, .5, 0.), .5), 0.)
        self.assertEqual(recess_mask(self.recesses, 5, 10, (1., .5, 0.), .5), 1.)

    def test_duplicate_occurrence_and_inconsistent_winding_fail(self):
        with self.assertRaisesRegex(ValueError, "unique"):
            build_recesses([self.occ[0]]*2)
        bad = T[:2]+((1,2,4),)
        with self.assertRaisesRegex(ValueError, "winding"):
            build_recesses([(5,self.concave,bad,[10,10,20])])


if __name__ == "__main__":
    if sys.argv[1:] != ["--self-test"]:
        raise SystemExit("usage: material_aging_recess.py --self-test")
    res = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(Tests))
    raise SystemExit(int(not res.wasSuccessful()))
