"""Exact finite visibility and live completion regressions.

This tests a bounded CPU reference, not a native shader fence or a
complete optical/caustic connection.
"""
from dataclasses import replace
from fractions import Fraction as Q
import struct
import unittest

from boundary import Ray, Unresolved, classify, intersection
from certified_bvh import CandidateBudgetExceeded, CertifiedBvh
from continuation import Continuation
from deferred_trace_queue import Address, DeferredQueue, Result, resolve
from test_deferred_trace_queue import lease


def packed_face(x, owner, *, glass=False, back=False):
    yz = ((0, 0), (0, 2), (2, 0))
    if back:
        yz = yz[0], yz[2], yz[1]
    row = [0.] * 36
    for i, (y, z) in zip((0, 4, 8), yz, strict=True):
        row[i:i+3] = x, y, z
    row[3] = owner
    row[35] = 1.53 if glass else 0
    return struct.pack("<36f", *row)


def packed_scene(*faces):
    def node(start, count):
        return struct.pack("<3fI3fI", 0, 0, 0, start, 8, 2, 2, count)
    n = len(faces)
    if n <= 4:
        bvh = node(0, n)
    else:
        mid = n // 2
        bvh = node(1, 0) + node(0, mid) + node(mid, n - mid)
    return b"".join(faces), bvh


def shell(*blockers, reverse=False):
    faces = [packed_face(0, 1, glass=True),
             packed_face(3, 1, glass=True, back=True), *blockers]
    return CertifiedBvh(*packed_scene(*(faces[::-1] if reverse else faces)))


CAMERA = Ray((-1, Q(1,4), Q(1,4)), (1, 0, 0))
ULP = Q(1, 2**23)


def enter(model):
    front = model.first_event(CAMERA).event
    return Continuation.from_hit(CAMERA, front, (1, 0, 0), "transmit", model.revision)


class OpticalVisibility(unittest.TestCase):
    def test_exact_inside_blocker_does_not_authorize_surface_shading(self):
        for reverse in (False, True):
            model = shell(packed_face(Q(1,2), 7), reverse=reverse)
            carry = enter(model)
            found = model.finite_visibility(carry.ray, continuation=carry, end=1)
            self.assertEqual(found.state, "opaque-blocked")
            self.assertIsNone(found.event)
            self.assertEqual([(h.triangle.owner, h.t) for h in found.blocker], [(7, Q(1,2))])
            with self.assertRaisesRegex(Unresolved, "impossible opaque"):
                model.first_event(carry.ray, continuation=carry, end=1)

    def test_exclusive_endpoint_does_not_make_an_in_medium_miss_clear(self):
        for reverse in (False, True):
            for x in (1-ULP, 1, 1+ULP):
                model = shell(packed_face(x, 7), reverse=reverse)
                carry = enter(model)
                found = model.finite_visibility(carry.ray, continuation=carry, end=1)
                if x < 1:
                    self.assertEqual(found.state, "opaque-blocked")
                    self.assertEqual(found.blocker[0].t, x)
                else:
                    self.assertEqual(found.state, "needs-optical-transport")
                    self.assertEqual(found.blocker, ())
                    self.assertIsNone(found.event)

    def test_geometric_blocker_never_accepts_a_mismatched_exact_anchor(self):
        model = shell(packed_face(Q(1,2), 7))
        carry = enter(model)
        wrong = replace(carry, previous=replace(carry.previous, point=CAMERA.origin))
        with self.assertRaisesRegex(Unresolved, "invalid exact source"):
            model.finite_visibility(wrong.ray, continuation=wrong, end=1)

    def test_exit_precedes_outside_blocker_equal_exit_refuses(self):
        for reverse in (False, True):
            model = shell(packed_face(Q(7,2), 7), reverse=reverse)
            carry = enter(model)
            first = model.finite_visibility(carry.ray, continuation=carry, end=4)
            self.assertEqual((first.state, first.event.kind),
                             ("needs-optical-transport", "glass-exit"))
            exterior = Continuation.from_hit(carry.ray, first.event, (1, 0, 0),
                                             "transmit", model.revision)
            downstream = model.finite_visibility(exterior.ray, continuation=exterior, end=1)
            self.assertEqual((downstream.state, downstream.blocker[0].t),
                             ("opaque-blocked", Q(1,2)))
            self.assertEqual(model.finite_visibility(
                exterior.ray, continuation=exterior, end=Q(1,2)).state, "clear")
            contact = shell(packed_face(3, 7), reverse=reverse)
            incoming = enter(contact)
            with self.assertRaisesRegex(Unresolved, "coincident owners"):
                contact.finite_visibility(incoming.ray, continuation=incoming, end=4)

    def test_ambiguous_blockers_foreign_source_and_capacity_do_not_become_clear(self):
        aligned = shell(packed_face(1, 7), packed_face(1, 8))
        carry = enter(aligned)
        with self.assertRaisesRegex(Unresolved, "coincident owners"):
            aligned.finite_visibility(carry.ray, continuation=carry, end=2)
        back = shell(packed_face(1, 7, back=True))
        backward = enter(back)
        with self.assertRaisesRegex(Unresolved, "impossible opaque"):
            back.finite_visibility(backward.ray, continuation=backward, end=2)
        with self.assertRaisesRegex(Unresolved, "stale"):
            back.finite_visibility(carry.ray, continuation=carry, end=2)
        with self.assertRaises(CandidateBudgetExceeded):
            aligned.finite_visibility(carry.ray, continuation=carry, end=2, max_candidates=1)


class CompletionOwnership(unittest.TestCase):
    def setUp(self):
        self.model = lease(geometry=packed_scene(packed_face(0, 2), packed_face(1, 3)))
        self.first = Address(100, 200, 17, 3)
        self.second = Address(101, 200, 17, 3)

    def test_short_horizon_miss_cannot_clear_a_live_longer_segment(self):
        q = DeferredQueue(self.model, 2)
        q.submit(self.first, CAMERA, end=1)
        q.submit(self.second, CAMERA, end=3)
        short, long = q.claim(), q.claim()
        absent = resolve(short)
        self.assertEqual(absent.state, "miss")
        with self.assertRaisesRegex(Unresolved, "not the exact completion"):
            q.publish(replace(absent, claim=long))
        self.assertEqual(q.publish(absent).state, "miss")
        self.assertEqual(q.publish(resolve(long)).state, "hit")

    def test_plausible_same_claim_later_hit_cannot_replace_the_first(self):
        q = DeferredQueue(self.model, 1)
        q.submit(self.first, CAMERA, end=3)
        c = q.claim()
        exact = resolve(c)
        later = intersection(CAMERA, self.model.bvh._triangle(1))
        self.assertIn(later.triangle.primitive, exact.receipt.candidates.triangles)
        fake = replace(exact, receipt=replace(exact.receipt, event=classify(CAMERA, (later,))))
        with self.assertRaisesRegex(Unresolved, "not the exact completion"):
            q.publish(fake)
        for state in ("refused", "retry"):
            with self.assertRaisesRegex(Unresolved, "not the exact completion"):
                q.publish(Result(c, state))
        self.assertEqual(q.publish(exact).receipt.event.hits[0].triangle.primitive, 0)


if __name__ == "__main__":
    unittest.main()
