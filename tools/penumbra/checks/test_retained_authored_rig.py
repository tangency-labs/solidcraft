import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from retained_authored_rig import build, verify_archive


def capture(lights, encode=False):
    data = {"job": {"options": {"lighting": lights}}}
    return {"saved_shot": {"resolved_setup_json": json.dumps(data) if encode else data}}


class RetainedAuthoredRigTests(unittest.TestCase):
    def setUp(self):
        self.lights = dict(area_lights=[{"center": [1, 2, 3], "radiance": [3, 5, 7]}],
                           punctual_lights=[{"intensity": 2}, {"intensity": 3, "cone": {}}],
                           environment=[0.1, 0.2, 0.3], sun=None)

    def test_exact_lights_replace_outdated_values(self):
        receiver = dict(area_lights=[{}], light={}, environment=[0, 0, 0],
                        extra_punctual_lights=[], distinct_facet_pairs=True)
        for encode in [True, False]:
            result = build(capture(self.lights, encode), receiver)
            self.assertEqual(result["area_lights"], self.lights["area_lights"])
            self.assertEqual([result["light"]] + result["extra_punctual_lights"],
                             self.lights["punctual_lights"])
            self.assertEqual(result["environment"], self.lights["environment"])
            self.assertTrue(result["distinct_facet_pairs"])
        self.assertEqual(receiver["environment"], [0, 0, 0])

    def test_unsupported_lights_fail_instead_of_being_dropped(self):
        for changes in [dict(sun={}), dict(punctual_lights=[]), dict(area_lights=[{}]*16),
                        dict(punctual_lights=[{}]*9), dict(environment=[0, 0])]:
            with self.subTest(changes=changes):
                with self.assertRaises(ValueError):
                    build(capture(dict(self.lights, **changes)), {})


    def test_selected_archive_identity(self):
        with TemporaryDirectory() as root:
            path = Path(root) / "design.sc"
            path.write_bytes(b"selected design")
            expected = hashlib.sha256(path.read_bytes()).hexdigest()
            verify_archive({"archive_sha256": expected}, path)
            with self.assertRaisesRegex(ValueError, "does not match"):
                verify_archive({"archive_sha256": "0"*64}, path)
