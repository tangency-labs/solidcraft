"""Portable regressions for guards absent from the isolated native glass ABI."""
from dataclasses import replace
from fractions import Fraction as Q
import unittest

from boundary import Unresolved, intersection
from candidate_queue import Bound, decide
from certified_bvh import CandidateBudgetExceeded
from deferred_trace_queue import Address, DeferredQueue, SceneLease, Scope, resolve
from owned_glass_exit import certify_owned_exit
from test_exact_boundary_dispatch import TINY, context, plane, packet, cert, run, finish
import test_owned_glass_exit as glass_fixture


class NativeGlassAdmissionReview(unittest.TestCase):
    def test_selected_exit_certificate_does_not_cover_earlier_positive(self):
        too_late = plane(2*TINY, 11, exit=True)
        closer = plane(TINY, 10, exit=True)
        c = context(closer, too_late)
        self.assertEqual(intersection(c.transport().ray,too_late).t, 2*TINY)
        only_late = (cert(11,2*TINY),)
        self.assertEqual(decide(only_late,4).status,"fast")
        self.assertIn("omitted retained",run(c,packet(c,*only_late)).reason)
        self.assertIn("hid an exact primitive",run(c,packet(c,*only_late,Bound(10,"miss"))).reason)
        self.assertIn("lower bound pruned",
                      run(c,packet(c,*only_late,Bound(10,"defer",3*TINY))).reason)
        correct = finish(c,run(c,packet(c,*only_late,Bound(10,"defer",TINY))))
        self.assertEqual(correct.event.facets,((10,False),))
        self.assertEqual(correct.event.travel,TINY)

    def test_touching_bound_cannot_exclude_an_earlier_uncertain_competitor(self):
        # The strict exclusion is competitor.lower > winner.upper, never >=.
        for lower in (None,Q(0),TINY):
            self.assertEqual(decide((cert(10),Bound(11,"defer",lower)),2).status,"refine")
            self.assertEqual(decide((cert(10),Bound(11,"defer",lower)),1).status,"overflow")
        self.assertEqual(decide((cert(10),Bound(11,"defer",2*TINY)),1).status,"fast")

    def test_wrong_travel_on_valid_same_medium_exit_contradicts_exact_endpoint(self):
        setup = glass_fixture.OwnedExitTest()
        setup.setUp()
        result = certify_owned_exit(setup.snapshot,setup.camera,setup.prefix,setup.native,1)
        correct = Q(result.exact_legacy_distance())
        wrong = correct / 2
        # Both values are finite and positive, same primitive, ray, medium
        # and direction. Only the exact endpoint proof detects substitution.
        self.assertGreater(wrong,0)
        self.assertNotEqual(setup.native.at(wrong),result.endpoint.hi)
        self.assertEqual(setup.native.at(correct),result.endpoint.hi)

    def test_bad_second_source_aborts_entire_trusted_host_batch(self):
        setup = glass_fixture.OwnedExitTest()
        setup.setUp()
        old = SceneLease(Scope(7,8,9,10),setup.snapshot,b"original camera",(4,3,2,1),2,3)
        new = replace(old,scope=Scope(7,8,10,11),camera=b"different camera")
        q = DeferredQueue(old,2)
        a,b = Address(4,3,1,1),Address(5,3,1,1)
        good = (a,setup.camera,None,None)
        for malformed in ((b,None,None,None),(b,setup.camera,None,object())):
            with self.assertRaises((TypeError,Unresolved)):
                q.submit_batch((good,malformed),expected_lease=old)
            self.assertIsNone(q.claim())
        q.rotate(new)
        with self.assertRaisesRegex(Unresolved,"stale scene lease"):
            q.submit_batch((good,(b,setup.camera,None,None)),expected_lease=old)
        self.assertIsNone(q.claim())
        q.submit_batch((good,(b,setup.camera,None,None)),expected_lease=new)
        self.assertEqual(q.publish(resolve(q.claim())).state,"hit")

    def test_two_slot_overflow_never_admits_first_prefix(self):
        setup = glass_fixture.OwnedExitTest()
        setup.setUp()
        lease = SceneLease(Scope(7,8,9,10),setup.snapshot,b"camera",(4,3,2,1),2,3)
        q = DeferredQueue(lease,1)
        rows = tuple((Address(x,3,1,1),setup.camera,None,None) for x in (4,5))
        with self.assertRaises(CandidateBudgetExceeded):
            q.submit_batch(rows,expected_lease=lease)
        self.assertIsNone(q.claim())
        q.submit_batch(rows[:1],expected_lease=lease)
        self.assertEqual(q.publish(resolve(q.claim())).state,"hit")
