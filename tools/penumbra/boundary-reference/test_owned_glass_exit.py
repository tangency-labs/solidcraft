from fractions import Fraction as Q
import unittest

from boundary import Ray, Unresolved
from certified_bvh import CertifiedBvh
from owned_glass_exit import certify_owned_exit
from run_deferred_glass_wavefront import scene
from transport_history import Step


class OwnedExitTest(unittest.TestCase):
    def setUp(self):
        _, geo, tree = scene(0.25)
        self.snapshot = CertifiedBvh(geo,tree)
        self.camera = Ray((0,Q(1,2),0),(0,0,-1))
        self.native = Ray((0,Q(1,2),-1),(0,0,-1))
        entry = self.snapshot.first_event(self.camera).event.hits[0].triangle.primitive
        self.prefix = [Step((entry,),"transmit",self.native.direction)]

    def test_exact_back_face_after_owned_entry(self):
        cert = certify_owned_exit(self.snapshot,self.camera,self.prefix,self.native,1)
        self.assertEqual(cert.exact_legacy_distance(),0.25)
        self.assertNotEqual(cert.source,cert.primitive)
        self.assertEqual(cert.endpoint.hi,(0,Q(1,2),Q(-5,4)))

    def test_origin_drift_is_an_enclosure_not_permission_to_resume(self):
        drift = Ray((0,Q(1,2),-1+Q(1,2**30)),self.native.direction)
        cert = certify_owned_exit(self.snapshot,self.camera,self.prefix,drift,1)
        self.assertFalse(cert.native_origin_matches)
        with self.assertRaisesRegex(Unresolved,"cannot represent"):
            cert.exact_legacy_distance()

    def test_nondyadic_distance_cannot_be_sent_as_f32(self):
        retained = Ray(self.native.origin,(0,0,-Q(3,4)))
        prefix = [Step(self.prefix[0].expected_facets,"transmit",retained.direction)]
        cert = certify_owned_exit(self.snapshot,self.camera,prefix,retained,1)
        (lo,hi), *_ = cert.travel.enclose()
        self.assertLessEqual(lo,Q(1,3))
        self.assertLessEqual(Q(1,3),hi)
        with self.assertRaisesRegex(Unresolved,"cannot represent"):
            cert.exact_legacy_distance()

    def test_wrong_medium_direction_source_and_capacity(self):
        wrong_dir = Ray(self.native.origin,(0,0,1))
        wrong_slot = [Step((self.prefix[0].expected_facets[0]+1,),"transmit",self.native.direction)]
        for expected_rx,prefix,native,owner,cap in (
            ("medium", self.prefix,self.native,2,8192),
            ("direction", self.prefix,wrong_dir,1,8192),
            ("source history",wrong_slot,self.native,1,8192),
            ("candidate budget",self.prefix,self.native,1,1),
        ):
            with self.subTest(expected_rx=expected_rx), self.assertRaisesRegex(Unresolved,expected_rx):
                certify_owned_exit(self.snapshot,self.camera,prefix,native,owner,candidate_limit=cap)


if __name__ == "__main__":
    unittest.main()
