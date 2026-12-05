"""Finite exact fallback obligations for closed opaque triangle meshes."""
from dataclasses import replace
from fractions import Fraction as Q
import unittest

from boundary import Ray
from closed_carrier_path import Carrier, Scene
from continuation import OriginWords
from positive_front_runtime import Capture, Packet, route
from precision_replay_gate import SampleKey
from test_closed_carrier_path import cube

MISS = (0., 0., 0., 0.)
DEFER = (2., 0., 0., 0.)
GAP = Q(1, 2**35)
SAMPLE = SampleKey("closed exact refinement", 13, 61, 2, 5)
BOX = Carrier(1, cube(1, (0, 0, 0), (1, 1, 1)))
SCENE = Scene("closed exact fallback", (BOX,))
SEAM = Ray((-1, Q(1, 2), Q(1, 2)), (1, 0, 0))


def capture(ray=SEAM, *, scene=SCENE, previous=None, end=None):
    return Capture(scene, ray, OriginWords.from_point((0, 0, 0), ray.origin),
                   SAMPLE, previous, end)


def retry(c, changed, *, budget=None):
    table = tuple(changed.get(p, MISS) for p in c.ids)
    packet = Packet(c.key, True, table)
    return route(c, packet, exact_budget=len(table) if budget is None else budget, queue_capacity=4)


class ClosedCarrierFallbackTests(unittest.TestCase):
    def test_unordered_barycentric_seam_retries_and_keeps_complete_group(self):
        for facets in (BOX.facets, BOX.facets[::-1]):
            scene = Scene(SCENE.revision, (Carrier(1, facets),))
            c = capture(scene=scene, end=1 + GAP)
            rows = {100: DEFER, 101: DEFER, 102: (1., 0., 2., 2.)}
            self.assertEqual(retry(c, rows, budget=11).action, "exact_pending")
            h = retry(c, rows)
            self.assertEqual((h.action, h.ids, h.interval, h.point),
                             ("exact_entry", (100, 101), (1, 1), SEAM.at(1)))

    def test_longitudinal_interval_touching_exclusive_end_requires_exact(self):
        ray = Ray((-1, Q(1, 4), Q(3, 4)), (1, 0, 0))
        c = capture(ray, end=1)
        self.assertIsNotNone(c.payload)
        id_, = SCENE.first(ray).primitives
        rows = {id_: (1., 1., 0.999999, 1.000001)}
        self.assertEqual(retry(c, rows, budget=0).action, "exact_pending")
        self.assertEqual(retry(c, rows).action, "exact_escape")
        c = replace(c, end=1 + GAP)
        self.assertEqual(retry(c, rows).ids, (id_,))

    def test_exact_refinement_distinguishes_interior_seam_and_corner(self):
        for y in (Q(1, 2) - GAP, Q(1, 2) + GAP):
            c = capture(Ray((-1, y, Q(1, 2)), (1, 0, 0)))
            result = retry(c, {100: DEFER, 101: DEFER})
            self.assertEqual(result.action, "exact_entry")
            self.assertEqual(len(result.ids), 1)
        c = capture(Ray((-1, -1, Q(1, 2)), (1, 1, 0)), end=2)
        r = retry(c, {100: DEFER, 101: DEFER})
        self.assertEqual(r.action, "unresolved")
        self.assertIn("ambiguous first opaque", r.reason)

    def test_closed_reflection_keeps_sub_epsilon_distinct_next_boundary(self):
        other = Carrier(2, cube(2, (-2 * GAP, 0, 0), (-GAP, 1, 1)))
        scene = Scene("two closed surfaces", (BOX, other))
        # Authenticate the prior from within the gap without crossing the other shell.
        incident = Ray((-GAP / 2, Q(1, 2), Q(1, 2)), (1, 0, 0))
        prior = scene.first(incident)
        reflected = Ray(prior.point, (-1, 0, 0))
        c = capture(reflected, scene=scene, previous=prior, end=2**20)
        result = retry(c, {})
        self.assertEqual((result.action, result.ids, result.interval),
                         ("exact_entry", (202, 203), (GAP, GAP)))
        self.assertEqual(retry(replace(c, end=GAP), {}).action, "exact_escape")
        self.assertIn("strictly outward", retry(replace(c, ray=Ray(prior.point, (1, 0, 0))), {}).reason)


if __name__ == "__main__":
    unittest.main()
