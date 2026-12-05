import math
import struct
import unittest

from boundary import Ray
from run_retained_camera_entry import EXTERIOR_SEEDS, exterior_request, pack_exterior_ray
from run_deferred_glass_wavefront import PATH_BYTES, path_ray


class ExteriorFixtureTests(unittest.TestCase):
    def test_ray_begins_in_air_with_no_scene_hit_or_seeded_refraction(self):
        ray=Ray((3,4,5),(2,0,-2))
        words=pack_exterior_ray(ray,EXTERIOR_SEEDS[0])
        self.assertEqual(len(words),PATH_BYTES)
        actual=path_ray(words)
        self.assertEqual(actual.origin,ray.origin)
        self.assertAlmostEqual(math.sqrt(sum(v*v for v in actual.direction)),1)
        self.assertEqual(struct.unpack_from("<4I",words,144),(31,0xffffffff,0,0))
        self.assertEqual(struct.unpack_from("<4f",words,160),(0.,0.,0.,0.))
        self.assertEqual(struct.unpack_from("<4f",words,48),(0.,0.,0.,0.))

    def test_request_refuses_to_change_camera_batch_bound(self):
        ray=Ray((3,4,5),(2,0,-2))
        with self.assertRaisesRegex(ValueError,"two exterior"):
            exterior_request(bytes(144),bytes(32),[ray])
