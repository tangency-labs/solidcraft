import copy
from pathlib import Path
import tempfile
import unittest

from opus_release_gates import BASE, Refused, compare, evidence, read, vehicle

PUBLIC = Path(__file__).with_name("evidence")


def baseline():
    targets = [{"id": i} for i in range(BASE["body_count"])]
    bodies = [
        {"ordinal": i, "stable_target": key, "triangles": 1 if i else BASE["triangles"] - 510}
        for i, key in enumerate(targets)
    ]
    setup = {"width": 3840, "height": 2160,
             "job": {"method": "gpu_path", "options": {
                 "samples": 256, "max_depth": 16, "tone_map": "aces_fitted",
                 "lighting": {"area_lights": [{}] * 4,
                              "punctual_lights": [{}] * 5 + [{"cone": {}}] * 2},
                 "aging": [{"fixture_sequence": i} for i in range(7)],
             }},
             "surfaces": [{"target": t, "source": i} for i, t in enumerate(targets[:104])],
             "coats": [{"target": t, "coat": i} for i, t in enumerate(targets[:6])],
             "optics": [{"target": t, "optics": {"boundary": "closed_mesh", "shadow_transmission": True}}
                        for t in targets[:30]]}
    return {"bodies": bodies}, {"setup": setup}


class ArchiveGates(unittest.TestCase):
    def setUp(self):
        self.x, self.s = baseline()
        self.y, self.t = copy.deepcopy((self.x, self.s))

    def test_both_modes_keep_scope_false(self):
        self.assertFalse(compare(self.x, self.s, self.y, self.t, "iv")["render_qualified"])
        self.y["bodies"].append({"ordinal": 511, "stable_target": {"id": 511}, "triangles": 90})
        self.t["setup"]["width"] = 1920
        self.t["setup"]["job"]["options"]["samples"] = 16
        summary = compare(self.x, self.s, self.y, self.t, "v")
        self.assertEqual(summary["original_occurrences_preserved"], 511)
        self.assertEqual(summary["total_occurrences"], 512)
        self.assertFalse(summary["render_qualified"])

    def test_compatibility_copy_cannot_pass_full_source_claim(self):
        self.t["setup"]["optics"][0]["optics"]["shadow_transmission"] = False
        with self.assertRaisesRegex(Refused, "untouched"):
            compare(self.x, self.s, self.y, self.t, "iv")
        self.y["bodies"].append({"ordinal": 511, "stable_target": {"id": 511}, "triangles": 90})
        with self.assertRaisesRegex(Refused, "optics"):
            compare(self.x, self.s, self.y, self.t, "v")

    def test_equal_counts_cannot_hide_swapped_meshes_or_aging(self):
        self.y["bodies"][0]["triangles"] -= 1
        self.y["bodies"][1]["triangles"] += 1
        with self.assertRaisesRegex(Refused, "occurrence"):
            compare(self.x, self.s, self.y, self.t, "iv")
        self.y = copy.deepcopy(self.x)
        self.y["bodies"].append({"ordinal": 511, "stable_target": {"id": 511}, "triangles": 90})
        self.t["setup"]["job"]["options"]["aging"].reverse()
        with self.assertRaisesRegex(Refused, "aging"):
            compare(self.x, self.s, self.y, self.t, "v")

    def test_duplicate_identity_refuses(self):
        self.y["bodies"][1]["stable_target"] = {"id": 0}
        with self.assertRaisesRegex(Refused, "duplicate stable"):
            compare(self.x, self.s, self.y, self.t, "iv")

    def test_same_count_different_light_type_and_material_refuse(self):
        self.y["bodies"].append({"ordinal": 511, "stable_target": {"id": 511}, "triangles": 90})
        self.t["setup"]["job"]["options"]["lighting"]["punctual_lights"][0] = {"cone": {}}
        with self.assertRaisesRegex(Refused, "lighting"):
            compare(self.x, self.s, self.y, self.t, "v")
        self.t = copy.deepcopy(self.s)
        self.t["setup"]["surfaces"][0]["source"] = -1
        with self.assertRaisesRegex(Refused, "surfaces"):
            compare(self.x, self.s, self.y, self.t, "v")

    def test_malformed_input_fails_at_read(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "malformed"
            for value in ('{"x":1,"x":2}', '{"x":NaN}'):
                p.write_text(value)
                with self.assertRaises(Refused):
                    read(p)

    def test_real_sanitized_evidence_and_live_generation(self):
        result = evidence(PUBLIC)
        self.assertEqual(result["original"]["inventory_checked"], 511)
        self.assertEqual(result["derivative"]["compatibility_bodies"], 701)
        self.assertFalse(result["derivative"]["render_qualified"])
        self.assertEqual(vehicle(PUBLIC)["airborne_frames"], 14)


if __name__ == "__main__":
    unittest.main()
