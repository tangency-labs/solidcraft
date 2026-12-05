import struct
from types import SimpleNamespace
import unittest

from optical_camera_grid import Camera, synthetic
from run_native_camera_grid import MISS, dielectric_step, request, verify, verify_bounce
from run_retained_camera_entry import pack_exterior_ray


class NativeCameraReceiptTests(unittest.TestCase):
    def setUp(self):
        src = synthetic(Camera(12,10,(0,0,9),(3,0,0),(0,2,0),(0,0,1),False,13))
        self.samples, self.raw = request(src,(3,6,2,1),4,bytes(144),bytes(32))
        self.paths = b"".join(pack_exterior_ray(p.ray,p.post_primary_rng) for p in self.samples)
        self.receipt = self.paths+struct.pack("<3I",2,0,1)+self.paths
        self.empty = SimpleNamespace(first_event=lambda ray: SimpleNamespace(event=None))

    def test_tile_uniform_retains_full_film_coordinates(self):
        self.assertEqual(struct.unpack_from("<4I",self.raw,112),(2,1,13,4))
        self.assertEqual(struct.unpack_from("<4I",self.raw,7344),(12,10,3,6))
        counts,_,rows,_ = verify(self.samples,self.empty,self.receipt)
        self.assertEqual(counts,{"miss":2})
        self.assertEqual(tuple(rows),(75,76))

    def test_duplicate_queue_id_is_not_a_valid_packet(self):
        bad = self.paths+struct.pack("<3I",2,0,0)+self.paths
        with self.assertRaisesRegex(ValueError,"queue addresses"):
            verify(self.samples,self.empty,bad)

    def test_rng_relabelling_and_false_geometry_both_refuse(self):
        bad = bytearray(self.receipt)
        struct.pack_into("<I",bad,144,0)
        with self.assertRaisesRegex(ValueError,"sample lineage"):
            verify(self.samples,self.empty,bad)
        bad = bytearray(self.receipt)
        self.assertEqual(struct.unpack_from("<I",bad,352+12+148),(MISS,))
        struct.pack_into("<I",bad,352+12+148,0)
        with self.assertRaisesRegex(ValueError,"false hit"):
            verify(self.samples,self.empty,bad)

    def test_exact_normal_incidence_transmits_or_reflects_for_independent_draw(self):
        branches={}
        for rng in range(512):
            _,direction,transmitted,gain=dielectric_step(rng,(0.,0.,-1.),(0.,0.,1.),1.52)
            branches[transmitted]=(tuple(direction),gain)
        self.assertEqual(branches,{True:((0.,0.,-1.),(1./1.52)**2),False:((0.,0.,1.),1.)})

    def test_shade_cannot_queue_misses_or_relabel_the_first_hit(self):
        _,_,base,kinds=verify(self.samples,self.empty,self.receipt)
        counts,_=verify_bounce(self.samples,self.empty,base,kinds,self.paths+bytes(4))
        self.assertEqual(counts,{"miss":2})
        with self.assertRaisesRegex(ValueError,"empty exterior ray"):
            verify_bounce(self.samples,self.empty,base,kinds,self.paths+struct.pack("<2I",1,0))
        data=bytearray(self.paths+bytes(4))
        struct.pack_into("<I",data,148,5)
        with self.assertRaisesRegex(ValueError,"first hit"):
            verify_bounce(self.samples,self.empty,base,kinds,data)
