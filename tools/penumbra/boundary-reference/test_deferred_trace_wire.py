from fractions import Fraction as Q
import math
import unittest

from boundary import Unresolved
from deferred_trace_queue import DeferredQueue, resolve
from deferred_trace_wire import BATCH_HEADER, MAGIC, PACKET, decode, ingest, ingest_gpu_batch
from test_deferred_trace_queue import lease


def packet(l, *, x=100, sample=17, bounce=3, hi=(0.,.25,.25),lo=(-2.**-40,0.,0.),
           d=(1.,0.,0.),end=0.,flags=0,reserved=0,scene=None,camera=None,magic=MAGIC):
    k=l.scope
    return PACKET.pack(magic,k.session,k.serial,k.generation,k.tile_epoch,x,200,sample,bounce,
                       bytes.fromhex(l.bvh.revision) if scene is None else scene,
                       bytes.fromhex(l.camera_revision) if camera is None else camera,
                       *hi,*lo,*d,end,flags,reserved)


class DeferredWireTests(unittest.TestCase):
    def setUp(self):
        self.lease=lease()

    def test_exact_low_word_and_exclusive_wire_horizon(self):
        raw=packet(self.lease,end=2.**-40)
        r=decode(raw,self.lease)
        self.assertEqual(len(raw),168)
        self.assertEqual(r.ray.origin[0],-Q(1,2**40))
        q=DeferredQueue(self.lease,2)
        ingest(q,raw,self.lease)
        self.assertEqual(q.publish(resolve(q.claim())).state,"miss")
        next_cut=packet(self.lease,sample=18,end=2.**-40*(1+2.**-23))
        ingest(q,next_cut,self.lease)
        self.assertEqual(q.publish(resolve(q.claim())).state,"hit")

    def test_scope_and_two_capture_digests_are_checked(self):
        raw=packet(self.lease)
        with self.assertRaisesRegex(Unresolved,"scope"):
            decode(raw,lease(6))
        for kw in (dict(scene=bytes(32)),dict(camera=bytes(32))):
            with self.assertRaisesRegex(Unresolved,"geometry or camera"):
                decode(packet(self.lease,**kw),self.lease)
        with self.assertRaisesRegex(Unresolved,"camera"):
            decode(raw,lease(5,b"same epoch but different camera"))

    def test_untyped_medium_or_malformed_numeric_fields_refuse(self):
        for kw in (dict(flags=1),dict(reserved=0x80000000),dict(end=-0.),
                   dict(end=-1.),dict(end=math.inf),dict(d=(0.,0.,0.)),dict(hi=(math.nan,0.,0.))):
            with self.assertRaises(Unresolved):
                decode(packet(self.lease,**kw),self.lease)
        with self.assertRaisesRegex(Unresolved,"size"):
            decode(packet(self.lease)[:-1],self.lease)

    def test_faulted_or_dirty_batch_admits_no_prefix(self):
        q=DeferredQueue(self.lease,2)
        one=packet(self.lease)
        for raw in (BATCH_HEADER.pack(1,0,1,0)+one,
                    BATCH_HEADER.pack(1,0,0,0)+one+one):
            with self.assertRaises(Unresolved):
                ingest_gpu_batch(q,raw,self.lease,expected_count=1)
            self.assertIsNone(q.claim())
        with self.assertRaisesRegex(Unresolved,"incomplete"):
            ingest_gpu_batch(q,BATCH_HEADER.pack(1,0,0,0)+one+bytes(168),self.lease,expected_count=2)
        self.assertIsNone(q.claim())

    def test_duplicate_gpu_record_rejects_whole_batch(self):
        q=DeferredQueue(self.lease,2)
        one=packet(self.lease)
        with self.assertRaisesRegex(Unresolved,"duplicate"):
            ingest_gpu_batch(q,BATCH_HEADER.pack(2,0,0,0)+one+one,self.lease,expected_count=2)
        self.assertIsNone(q.claim())

    def test_queue_checks_active_lease_in_addition_to_wire_stamp(self):
        q=DeferredQueue(self.lease,2)
        old=packet(self.lease)
        new=lease(6)
        q.rotate(new)
        with self.assertRaisesRegex(Unresolved,"stale scene"):
            ingest(q,old,self.lease)
        with self.assertRaisesRegex(Unresolved,"outside"):
            ingest(q,packet(new,x=104),new)
        self.assertIs(ingest(q,packet(new),new).lease,new)


if __name__=="__main__":
    unittest.main()
