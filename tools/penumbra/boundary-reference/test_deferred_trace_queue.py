from dataclasses import replace
from fractions import Fraction as Q
from concurrent.futures import ThreadPoolExecutor
from threading import Event
import unittest

from boundary import Ray, Unresolved
from certified_bvh import CandidateBudgetExceeded, CertifiedBvh
from deferred_trace_queue import Address, Claim, DeferredQueue, Result, SceneLease, Scope, resolve
from test_certified_bvh import scene


def lease(epoch=5,cam=b"camera A",generation=11,geometry=None):
    return SceneLease(Scope(7,31,generation,epoch),CertifiedBvh(*(geometry or scene())),cam,
                      (100,200,4,4),64,12)


class QueueTests(unittest.TestCase):
    def setUp(self):
        self.lease=lease()
        self.a=Address(100,200,17,3)
        self.b=Address(101,200,17,3)
        self.ray=Ray((-1,Q(1,4),Q(1,4)),(1,0,0))
        self.other_ray=Ray((-1,Q(1,2),Q(1,2)),(1,0,0))

    def test_out_of_order_work_keeps_exact_pixel_and_no_double_publish(self):
        q=DeferredQueue(self.lease,2)
        a=q.submit(self.a,self.ray)
        b=q.submit(self.b,self.other_ray)
        ca,cb=q.claim(),q.claim()
        r1,r2=resolve(ca),resolve(cb)
        self.assertIs(q.publish(r2).claim.request,b)
        self.assertIs(q.publish(r1).claim.request,a)
        with self.assertRaisesRegex(Unresolved,"unowned"):
            q.publish(r1)
        with self.assertRaisesRegex(Unresolved,"duplicate"):
            q.submit(self.a,self.ray)

    def test_budget_retry_never_creates_a_miss_and_reserves_same_address(self):
        q=DeferredQueue(self.lease,1)
        a=q.submit(self.a,self.ray)
        c=q.claim()
        limited=resolve(c,max_candidates=1)
        self.assertEqual(limited.state,"retry")
        self.assertIsNone(q.publish(limited))
        with self.assertRaisesRegex(Unresolved,"duplicate"):
            q.submit(self.a,self.ray)
        c2=q.claim()
        self.assertIs(c2.request,a)
        self.assertEqual(c2.attempt,2)
        with self.assertRaisesRegex(Unresolved,"unowned"):
            q.publish(limited)
        self.assertEqual(q.publish(resolve(c2)).state,"hit")

    def test_old_lease_stays_held_until_worker_releases_after_rotation(self):
        q=DeferredQueue(self.lease,1)
        q.submit(self.a,self.ray)
        stale=q.claim()
        q.rotate(lease(6,b"camera B",generation=12))
        with self.assertRaises(CandidateBudgetExceeded):
            q.submit(self.a,self.ray)
        with self.assertRaisesRegex(Unresolved,"released; no output"):
            q.publish(resolve(stale))
        new=q.submit(self.a,self.ray)
        self.assertNotEqual(new.lease.camera_revision,stale.request.lease.camera_revision)
        self.assertEqual(q.publish(resolve(q.claim())).state,"hit")

    def test_duplicate_epoch_and_invalid_window_are_refused(self):
        q=DeferredQueue(self.lease,1)
        for a in (Address(99,200,1,1),Address(100,200,64,1),Address(100,200,1,12)):
            with self.assertRaisesRegex(Unresolved,"outside"):
                q.submit(a,self.ray)
        with self.assertRaisesRegex(Unresolved,"newer"):
            q.rotate(lease(5,b"camera B",generation=12))
        q.rotate()
        with self.assertRaisesRegex(Unresolved,"canceled"):
            q.submit(self.a,self.ray)

    def test_forged_and_foreign_receipts_do_not_free_real_work(self):
        q=DeferredQueue(self.lease,2)
        q.submit(self.a,self.ray)
        q.submit(self.b,self.other_ray)
        a,b=q.claim(),q.claim()
        r=resolve(a)
        with self.assertRaisesRegex(Unresolved,"unowned"):
            q.publish(replace(r,claim=Claim(a.request,a.attempt)))
        with self.assertRaisesRegex(Unresolved,"inconsistent"):
            q.publish(replace(r,claim=b))
        fake=replace(r,receipt=replace(r.receipt,candidates=replace(r.receipt.candidates,revision="another")))
        with self.assertRaisesRegex(Unresolved,"foreign geometry"):
            q.publish(fake)
        wrong_medium=replace(r,receipt=replace(r.receipt,event=replace(r.receipt.event,medium_before=17)))
        with self.assertRaisesRegex(Unresolved,"medium"):
            q.publish(wrong_medium)
        self.assertEqual(q.publish(r).state,"hit")
        self.assertEqual(q.publish(resolve(b)).state,"hit")

    def test_worker_running_when_new_lease_is_selected(self):
        q=DeferredQueue(self.lease,1)
        q.submit(self.a,self.ray)
        started,release=Event(),Event()
        def worker():
            c=q.claim()
            started.set()
            if not release.wait(5):
                raise TimeoutError("test lost the worker release")
            return q.publish(resolve(c))
        with ThreadPoolExecutor(max_workers=1) as pool:
            finished=pool.submit(worker)
            self.assertTrue(started.wait(5))
            try:
                current=lease(6)
                q.rotate(current)
                with self.assertRaises(CandidateBudgetExceeded):
                    q.submit(self.a,self.ray)
            finally:
                release.set()
            with self.assertRaisesRegex(Unresolved,"retired claim"):
                finished.result(timeout=5)
        self.assertIs(q.submit(self.a,self.ray).lease,current)

    def test_half_open_cut_and_completed_ledger_bound(self):
        q=DeferredQueue(self.lease,1,history_limit=1)
        q.submit(self.a,self.ray,end=1)
        self.assertEqual(q.publish(resolve(q.claim())).state,"miss")
        with self.assertRaisesRegex(CandidateBudgetExceeded,"ledger full"):
            q.submit(self.b,self.ray)
        n=lease(6)
        q.rotate(n)
        self.assertIs(q.submit(self.a,self.ray).lease,n)

if __name__=="__main__":
    unittest.main()
