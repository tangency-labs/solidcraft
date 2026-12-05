import contextlib
import copy
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest

from opus_release_gates import (BASE, SOURCE_AUTHORITY_NAME, Refused, compare, evidence,
                                main, read, read_native_readback, vehicle)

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

    def test_cli_source_and_optional_candidate_snapshots_are_independently_pinned(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        priv = root / "operator-authority"
        priv.mkdir()
        def install(path, value):
            raw = json.dumps(value, sort_keys=True).encode()
            path.write_bytes(raw)
            return hashlib.sha256(raw).hexdigest()
        source_inventory = root / "source-inventory.json"
        source_setup = root / "source-setup.json"
        trial_inventory = root / "candidate-I-private.json"
        trial_setup = root / "candidate-S-private.json"
        i0, s0 = install(source_inventory, self.x), install(source_setup, self.s)
        i1, s1 = install(trial_inventory, self.y), install(trial_setup, self.t)
        auth = priv / SOURCE_AUTHORITY_NAME
        authority = install(auth, {"inventory_sha256": i0, "setup_sha256": s0})
        args = ["compare", "iv", *map(str,(source_inventory,source_setup,trial_inventory,trial_setup)),
                "--evidence", str(priv)]
        def refused(extra):
            err = io.StringIO()
            with contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as caught:
                main(args+extra)
            self.assertEqual(caught.exception.code, 2)
            self.assertIn("evidence refused", err.getvalue())
            self.assertNotIn(str(root), err.getvalue())
            self.assertNotIn("candidate-I-private", err.getvalue())
        def accepted(extra):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                main(args+extra)
            return json.loads(out.getvalue())

        refused([])  # caller-provided authority is no longer self-validating
        trusted = ["--authority-pin",authority]
        candidate = ["--trial-inventory-pin",i1,"--trial-setup-pin",s1]
        self.assertFalse(accepted(trusted)["candidate_capture_pins_verified"])
        result = accepted(trusted+candidate)
        self.assertTrue(result["source_capture_pins_verified"])
        self.assertTrue(result["candidate_capture_pins_verified"])
        self.assertFalse(result["render_qualified"])
        refused(trusted+candidate[:2])  # either both or neither
        trial_inventory.write_bytes(trial_inventory.read_bytes()+b" ")
        refused(trusted+candidate)  # same JSON value, different capture
        source_inventory.write_bytes(source_inventory.read_bytes()+b" ")
        forged_i = hashlib.sha256(source_inventory.read_bytes()).hexdigest()
        install(auth, {"inventory_sha256": forged_i, "setup_sha256": s0})
        refused(trusted)  # recomputing private source pins cannot replace authority

    def test_capture_is_bounded_and_regular_and_decoded_values_stay_finite(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        p = root/"capture.json"
        p.write_text('{"x":1e309}')
        with self.assertRaisesRegex(Refused, "nonfinite"):
            read(p)
        with p.open("wb") as file:
            file.truncate(128<<20)
        with self.assertRaisesRegex(Refused, "byte budget"):
            read(p)
        p.write_text("{}")
        link = root/"alias.json"
        link.symlink_to(p)
        with self.assertRaisesRegex(Refused, "regular file"):
            read(link)

    def test_staged_readback_has_its_own_type_and_retains_snapshot_guards(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        p = root/"readback.json"
        stages = [{"bodies":[{}]}, {"name":"OPUS Master","setup":{}},
                  {"name":"Opus V","setup":{}},
                  {"name":"Opus V - finite-light compatibility","setup":{}}]
        p.write_text(json.dumps(stages))
        trusted = hashlib.sha256(p.read_bytes()).hexdigest()
        self.assertEqual(read_native_readback(p,trusted),stages)
        with self.assertRaisesRegex(Refused,"JSON object"):
            read(p)
        with self.assertRaisesRegex(Refused,"authorized pin"):
            read_native_readback(p,"0"*64)
        for malformed in (stages[:-1], stages+[{}], [stages[0], stages[2], stages[1], stages[3]],
                          [{"bodies":[]},*stages[1:]], [*stages[:-1],{"name":stages[-1]["name"],"setup":[]}]):
            p.write_text(json.dumps(malformed))
            with self.assertRaisesRegex(Refused,"native readback"):
                read_native_readback(p)
        p.write_text('[{"bodies":[{}],"bodies":[]},{},{},{}]')
        with self.assertRaisesRegex(Refused,"duplicate JSON key"):
            read_native_readback(p)
        p.write_text('[{"bodies":[{"x":1e309}]},{},{},{}]')
        with self.assertRaisesRegex(Refused,"nonfinite"):
            read_native_readback(p)

    def test_real_sanitized_evidence_and_live_generation(self):
        result = evidence(PUBLIC)
        self.assertEqual(result["original"]["inventory_checked"], 511)
        self.assertEqual(result["derivative"]["compatibility_bodies"], 701)
        self.assertFalse(result["derivative"]["render_qualified"])
        self.assertEqual(vehicle(PUBLIC)["airborne_frames"], 14)


if __name__ == "__main__":
    unittest.main()
