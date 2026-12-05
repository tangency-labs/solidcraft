import hashlib
import json
import unittest

from boundary import Triangle, intersection
from optical_camera_grid import Camera, archived, packet, synthetic


FIELDS = dict(width=24,height=18,eye=(0,0,9),right=(3,0,0),up=(0,2,0),back=(0,0,1),
              perspective=False,seed=13)


class CameraGridTests(unittest.TestCase):
    def setUp(self):
        self.src = synthetic(Camera(**FIELDS))

    def test_partial_window_matches_full_film_ray_addresses_not_a_render(self):
        full = packet(self.src,(0,0,24,18),(0,7))
        cut = packet(self.src,(10,4,3,7),(0,7))
        self.assertEqual(full.origin,"synthetic-camera")
        self.assertEqual(tuple(s for s in full.samples if 10<=s.x<13 and 4<=s.y<11),cut.samples)
        self.assertEqual(len(cut.samples),42)
        self.assertEqual(cut.samples[0].film_index,106)
        self.assertNotEqual(cut.samples[0].post_primary_rng,cut.samples[21].post_primary_rng)

    def test_spatial_grid_not_two_reused_directions_or_origins(self):
        focus = Triangle(0,1,"opaque",((-20,-20,0),(20,-20,0),(0,20,0)))
        rays = packet(self.src,(7,5,4,4),(1,)).samples
        self.assertEqual(len({s.ray.origin for s in rays}),16)
        self.assertEqual(len({s.ray.at(intersection(s.ray,focus).t) for s in rays}),16)
        cam = synthetic(Camera(**{**FIELDS,"perspective":True}))
        rays = packet(cam,(7,5,4,4),(1,)).samples
        self.assertEqual(len({s.ray.origin for s in rays}),1)
        self.assertEqual(len({s.ray.direction for s in rays}),16)

    def test_archived_camera_label_requires_pinned_bytes(self):
        raw = json.dumps({**FIELDS,"sample_model":"pcg","lens_radius":0}).encode()
        digest = hashlib.sha256(raw).hexdigest()
        archive = archived(raw,digest)
        a = packet(archive,(0,0,2,2),(4,))
        b = packet(self.src,(0,0,2,2),(4,))
        self.assertEqual(a.samples,b.samples)
        self.assertEqual((a.origin,a.archive_sha256),("digest-pinned-camera-archive",digest))
        with self.assertRaisesRegex(ValueError,"digest"):
            archived(raw+b" ",digest)
        bad = raw.replace(b'"pcg"',b'"unknown"')
        with self.assertRaisesRegex(ValueError,"supported"):
            archived(bad,hashlib.sha256(bad).hexdigest())

    def test_invalid_film_and_packet_budget_fail_closed(self):
        for window,ordinals in (((23,0,2,1),(0,)),((0,0,24,18),tuple(range(10))),
                                ((0,0,1,1),(3,3)),((0,0,1,1),(-1,))):
            with self.subTest(window=window,ordinals=ordinals), self.assertRaises(ValueError):
                packet(self.src,window,ordinals)

    def test_sobol_changes_camera_jitter_but_not_transport_rng(self):
        raw = json.dumps({**FIELDS,"sample_model":"sobol","lens_radius":0}).encode()
        model=archived(raw,hashlib.sha256(raw).hexdigest())
        pcg=packet(self.src,(7,5,4,4),(1,)).samples
        sobol=packet(model,(7,5,4,4),(1,)).samples
        self.assertEqual([x.post_primary_rng for x in pcg],[x.post_primary_rng for x in sobol])
        self.assertNotEqual([x.ray.origin for x in pcg],[x.ray.origin for x in sobol])
