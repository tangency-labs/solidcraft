"""Proof vectors for primitive-scoped zero handling; no native GPU claim."""
from dataclasses import replace
from fractions import Fraction as Q
import itertools
import unittest

from boundary import Ray, Triangle, classify, intersection
from candidate_queue import Bound
from exact_boundary_dispatch import Context, FastPacket, begin_exact, dispatch, retry_exact
from precision_replay_gate import SampleKey, Snapshot


ANCHOR = Q(2**20)
GAP = Q(1, 2**40)
RANGE = Q(2**25)
IN = Ray((ANCHOR + 1, 0, 1), (-1, 1, 0))
OUT = (1, 0, 0)
STAMP = SampleKey("closed carrier", 20, 32, 1, 9)


def face(x, key, *, second=False, front=True, owner=7, lateral=0):
    a, b, c, d = ((x, lateral + y, z) for y, z in ((0, 0), (2, 0), (0, 2), (2, 2)))
    vertices = (b, d, c) if second else (a, b, c)
    return Triangle(key, owner, "opaque", vertices if front else vertices[::-1])


SOURCE = face(ANCHOR, 10)
SEAM = face(ANCHOR, 11, second=True)
NEAR = face(ANCHOR + GAP, 20, front=False, lateral=1)
FAR = face(ANCHOR + RANGE - 1, 21, front=False, lateral=1)


def context(*faces, admitted=(SOURCE, SEAM), horizon=RANGE, incoming=IN):
    prior = classify(incoming, [intersection(incoming, candidate) for candidate in admitted])
    return Context(Snapshot("primitive provenance", faces), incoming, prior,
                   OUT, "reflect", STAMP, horizon=horizon)


def dispatch_packet(c, bounds, *, zeros=(10, 11)):
    packet = FastPacket(c.snapshot.revision, c.token, True, bounds, zeros)
    return dispatch(c, packet, queue_capacity=8, max_interval_width=GAP)


def exact(c):
    candidate = begin_exact(c)
    assert candidate.action == "retry_exact", candidate
    return retry_exact(c, candidate.ticket, exact_budget=len(c.snapshot.triangles))


class ConsumedPrimitiveProvenanceTests(unittest.TestCase):
    def test_only_exact_source_group_ignored_across_all_inventory_permutations(self):
        self.assertIsNone(intersection(IN, NEAR))
        self.assertIsNone(intersection(IN, FAR))
        for faces in itertools.permutations((SOURCE, SEAM, NEAR, FAR)):
            c = context(*faces)
            for consume in ((10, 11), (11, 10)):
                hit = dispatch_packet(c, (Bound(20, "hit", GAP, GAP, True),
                                          Bound(21, "hit", RANGE - 1, RANGE - 1, True)),
                                      zeros=consume)
                self.assertEqual(hit.action, "fast_commit")
                self.assertEqual(hit.event.facets, ((20, True),))
                self.assertEqual(hit.event.travel, GAP)
                self.assertEqual(hit.point, (ANCHOR + GAP, 1, 1))
            self.assertEqual(exact(c).event, hit.event)

    def test_same_owner_positive_does_not_inherit_skip_from_source(self):
        c = context(SOURCE, SEAM, NEAR, FAR)
        far = Bound(21, "hit", RANGE - 1, RANGE - 1, True)
        claimed = dispatch_packet(c, (far,), zeros=(10, 11, 20))
        self.assertIn("previously owned event", claimed.reason)
        hidden = dispatch_packet(c, (Bound(20, "miss"), far))
        self.assertIn("hid an exact primitive", hidden.reason)
        pruned = dispatch_packet(c, (Bound(20, "defer", GAP * 2), far))
        self.assertIn("lower bound pruned", pruned.reason)
        self.assertEqual(exact(c).event.facets, ((20, True),))

    def test_unattested_twin_zero_is_not_inferred_from_owner_plane_or_vertices(self):
        duplicate = replace(SOURCE, primitive=12)
        c = context(SOURCE, SEAM, duplicate, NEAR)
        next_hit = Bound(20, "hit", GAP, GAP, True)
        bad = dispatch_packet(c, (next_hit,), zeros=(10, 11, 12))
        self.assertIn("previously owned event", bad.reason)
        deferred = dispatch_packet(c, (Bound(12, "defer", 0), next_hit))
        self.assertEqual(deferred.action, "retry_exact")
        truth = retry_exact(c, deferred.ticket, exact_budget=4)
        self.assertEqual(truth.action, "refused")
        self.assertIn("unconsumed interface", truth.reason)

    def test_triangle_group_cannot_be_inferred_from_a_partial_source_receipt(self):
        c = context(SOURCE, SEAM, NEAR, admitted=(SOURCE,))
        self.assertEqual(exact(c).action, "refused")
        self.assertIn("unconsumed interface", exact(c).reason)

    def test_still_finds_far_hit_when_near_geometry_absent(self):
        c = context(SOURCE, SEAM, FAR)
        hit = exact(c)
        self.assertEqual(hit.action, "exact_commit")
        self.assertEqual(hit.event.facets, ((21, True),))
        self.assertEqual(hit.event.travel, RANGE - 1)
        self.assertEqual(exact(replace(c, horizon=RANGE - 2)).reason, "exact exterior miss")

    def test_synthetic_fixtures_do_not_assert_prior_global_closest(self):
        # The dispatch API is explicitly conditional on an independently verified
        # previous hit. In this example the ray first crosses NEAR's plane in reverse
        # before reaching SOURCE, but the prior supplied by the test is SOURCE.
        occluded = Ray((ANCHOR + 1, 1, 1), (-1, 0, 0))
        c = context(SOURCE, SEAM, NEAR, incoming=occluded)
        self.assertLess(intersection(occluded, NEAR).t, c.previous.hits[0].t)
        self.assertEqual(exact(c).event.facets, ((20, True),))


if __name__ == "__main__":
    unittest.main()
