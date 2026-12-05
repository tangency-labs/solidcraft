"""Temporal gate integration through actual on-disk linear EXR frames."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import numpy as np

from check_denoise_quality import digest, read
from check_denoise_temporal import coverage_alignment, gate, read_pinned_frame, ROLES, MAX_MANIFEST_BYTES
from test_denoise_quality import exr


class TemporalTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.alpha = np.ones((32, 48), dtype=np.float32)
        self.alpha[:, :2] = 0

    def sequence(self, profile, cuts=None):
        rng = np.random.default_rng(108)
        frames = []
        prev = None
        for i in range(8 if profile == "cut" else 5):
            ref = np.full((32, 48, 3), .13, dtype=np.float32)
            x = 10 + (0 if profile == "static" else 3*i)
            ref[10:20, x:x+8] = [.4, .18, .9]
            if profile in ("subtle_preserved", "subtle_frozen"):
                ref[22:28, x:x+8, 0] += .035
            if profile == "cut" and i >= 4:
                ref[:, 23:36] += .4
            noise = rng.normal(0, .03, ref.shape).astype(np.float32)
            raw = ref + noise
            filtered = ref + noise*.01
            if prev is not None and profile == "lagging":
                filtered = prev + noise*.01
            if profile == "cut" and i < 4:
                # Small grade offset is constant within this shot. If the
                # hard cut is scored as motion, it skews the changed region.
                filtered[:, 23:36] -= .16
            if profile in ("subtle_preserved", "subtle_frozen"):
                raw[22:28] = ref[22:28] + noise[22:28] * .01
                if profile == "subtle_frozen":
                    filtered[22:28, x:x+8, 0] -= .035
                    filtered[22:28, 10:18, 0] += .035
            if profile == "mild_motion_loss":
                raw = ref + noise * .01
                filtered[10:20, x:x+8] -= (.15 * (ref[10:20, x:x+8] - .13))
            if profile == "flicker":
                filtered = filtered + (.12 if i % 2 else -.12)
            alpha = self.alpha.copy()
            if profile in ("silhouette", "ghost", "incompatible"):
                edge = slice(5 + i*4, 9 + i*4)
                alpha[3:9, edge] = .5
                ref[3:9, edge] *= .5
                raw[3:9, edge] *= .5
                filtered[3:9, edge] *= .5
                if profile == "ghost":
                    filtered[3:9, edge] += .5 if i % 2 else -.05
            if profile == "color":
                d = np.array([-.10, .54, 0.], dtype=np.float32)
                filtered[10:20, x:x+8] += d
            if profile in ("faint_edge", "faint_ghost"):
                edge = slice(5 + i*4, 9 + i*4)
                alpha[3:9, edge] = .875
                ref[3:9, edge] *= .875
                raw[3:9, edge] *= .875
                filtered[3:9, edge] *= .875
                if profile == "faint_ghost":
                    filtered[3:9, edge] += .2
            if profile in ("fractional_specular", "fractional_specular_frozen"):
                alpha[22:28, 4:44] = .42
                ref[22:28, 4:44] *= .42
                raw[22:28, 4:44] *= .42
                filtered[22:28, 4:44] *= .42
                color = np.array([.31, .12, .17], dtype=np.float32)
                ref[22:28, x:x+8] += color
                raw[22:28, x:x+8] += color
                spot_x = 10 if profile.endswith("_frozen") else x
                filtered[22:28, spot_x:spot_x+8] += color
            if profile == "constant_coverage_mismatch":
                alpha[20:30, 20:40] = .5
                ref[20:30, 20:40] *= .5
            # Same raw and derivative alpha but no coverage match to reference.
            input_alpha = self.alpha if profile in (
                "incompatible", "constant_coverage_mismatch"
            ) else alpha
            output_alpha = input_alpha.copy() if profile == "alpha" else input_alpha
            if profile == "alpha":
                output_alpha[2, 4] = .9
            row = {"index": i}
            for role, rgb, a in zip(ROLES, (raw, filtered, ref),
                                    (input_alpha, output_alpha, alpha)):
                rgb[alpha == 0] = 0
                p = self.root / f"{i}-{role}.exr"
                exr(p, rgb, a, role)
                row[role] = {"path": p.name, "sha256": digest(p)}
            frames.append(row)
            prev = ref
        manifest = self.root / "clip.json"
        sequence = {"frames": frames}
        if cuts is not None:
            sequence["camera_cuts"] = cuts
        manifest.write_text(json.dumps(sequence))
        return manifest

    def sequence_with_capture(self):
        manifest = self.sequence("preserved")
        envelope = json.loads(manifest.read_text())
        for i, frame in enumerate(envelope["frames"]):
            frame["capture"] = {
                "raw": {"state_sha256": format(i, "064x"), "rng_seed": i, "spp": 64},
                "reference": {"state_sha256": format(i, "064x"), "rng_seed": i + 10, "spp": 512},
                "derivative_raw_sha256": frame["raw"]["sha256"],
            }
        manifest.write_text(json.dumps(envelope))
        return manifest, envelope

    def test_provenance_pin_required_for_trusted_producer_declarations(self):
        bare = self.sequence("preserved")
        self.assertEqual(gate(bare)["capture_provenance"], "absent")
        with self.assertRaisesRegex(ValueError, "capture provenance required"):
            gate(bare, provenance_sha256=digest(bare))
        m, _ = self.sequence_with_capture()
        self.assertEqual(gate(m)["capture_provenance"], "unpinned_producer_declarations")
        pin = digest(m)
        report = gate(m, provenance_sha256=pin)
        self.assertTrue(report["accepted"])
        self.assertEqual(report["capture_provenance"], "pinned_producer_declarations")
        m.write_text(m.read_text() + "\n")
        with self.assertRaisesRegex(ValueError, "trusted provenance SHA-256"):
            gate(m, provenance_sha256=pin)

    def test_pin_cannot_make_misaligned_capture_claims_valid(self):
        cases = (
            ("reference", "state_sha256", "9" * 64, "evaluated frame state"),
            ("reference", "rng_seed", 0, "RNG seeds overlap"),  # same seed from another frame
            ("reference", "spp", 64, "more samples"),
            ("raw", "rng_seed", False, "malformed raw"),
            (None, "derivative_raw_sha256", "3" * 64, "derivative source"),
        )
        for role, key, value, error in cases:
            with self.subTest(key=key):
                m, envelope = self.sequence_with_capture()
                capture = envelope["frames"][-1]["capture"]
                (capture if role is None else capture[role])[key] = value
                m.write_text(json.dumps(envelope))
                with self.assertRaisesRegex(ValueError, error):
                    gate(m, provenance_sha256=digest(m))

    def test_matching_members_cannot_change_encoded_color_between_frames(self):
        for key, first, last in (
            ("colorInteropID", "lin_rec709", "lin_p3d65"),
            ("whiteLuminance", 100., 200.),
            ("renderingTransform", "masterLook", "newLook"),
        ):
            with self.subTest(key=key):
                m = self.sequence("preserved")
                envelope = json.loads(m.read_text())
                for frame in envelope["frames"]:
                    for role in ROLES:
                        claim = frame[role]
                        path = self.root / claim["path"]
                        rgb, alpha, *_ = read(path)
                        value = last if frame["index"] >= 3 else first
                        exr(path, rgb, alpha, role, **{key: value})
                        claim["sha256"] = digest(path)
                m.write_text(json.dumps(envelope))
                with self.assertRaisesRegex(ValueError, f"{key} mismatch"):
                    gate(m)

    def test_non_color_exr_cannot_be_a_color_comparison(self):
        path = self.root / "non-color.exr"
        rgb = np.zeros(self.alpha.shape + (3,), np.float32)
        exr(path, rgb, self.alpha, colorInteropID="data")
        with self.assertRaisesRegex(ValueError, "declares non-color data"):
            read(path)

    def test_constant_reference_mask_cannot_hide_a_visible_region(self):
        r = gate(self.sequence("constant_coverage_mismatch"))
        self.assertFalse(r["accepted"])
        self.assertTrue(all(x["static_pass"] and x["motion_pass"]
                            and x["coverage_edge_pass"] is None for x in r["transitions"]))
        self.assertTrue(all(x["visible_coverage_disagreement"] > .06
                            and not x["coverage_pass"] for x in r["per_frame_coverage"]))

    def test_coverage_declared_empty_does_not_count_as_matched_evidence(self):
        raw = np.zeros((300, 400), dtype=np.float32)
        ref = raw.copy()
        self.assertIsNone(coverage_alignment(raw, ref))
        raw[6, 6] = 1
        ref[7, 7] = 1
        self.assertEqual(coverage_alignment(raw, ref), 1)
        ref[6, 6] = 1
        ref[7, 7] = 0
        self.assertEqual(coverage_alignment(raw, ref), 0)

    def test_motion_preserved_while_flicker_falls(self):
        r = gate(self.sequence("preserved"))
        self.assertTrue(r["accepted"])
        self.assertEqual(len(r["transitions"]), 4)
        self.assertTrue(all(x["candidate_flicker_rmse"] < .001 for x in r["transitions"]))

    def test_in_range_motion_retention_can_still_regress_from_raw(self):
        r = gate(self.sequence("mild_motion_loss"))
        self.assertFalse(r["accepted"])
        for x in r["transitions"]:
            self.assertTrue(x["static_pass"])
            self.assertGreaterEqual(x["motion_retention_p05"], .80)
            self.assertLessEqual(x["motion_retention_p95"], 1.20)
            self.assertEqual(x["orthogonal_motion_outlier_pixels"], 0)
            self.assertGreater(x["candidate_motion_rmse"], .002 + x["raw_motion_rmse"])
            self.assertFalse(x["motion_no_regression"])
            self.assertFalse(x["motion_pass"])

    def test_frozen_low_contrast_texture_is_not_a_stable_clip(self):
        preserved = gate(self.sequence("subtle_preserved"))
        self.assertTrue(preserved["accepted"])
        self.assertTrue(all(x["subtle_motion_pass"] for x in preserved["transitions"]))
        frozen = gate(self.sequence("subtle_frozen"))
        self.assertFalse(frozen["accepted"])
        for x in frozen["transitions"]:
            self.assertTrue(x["static_pass"] and x["motion_pass"])
            self.assertEqual(x["subtle_motion_pixels"], 36)
            self.assertGreater(x["candidate_subtle_motion_rmse"], .019)
            self.assertLess(x["raw_subtle_motion_rmse"], .001)
            self.assertFalse(x["subtle_motion_pass"])

    def test_motion_lag_fails_even_with_quiet_static_context(self):
        r = gate(self.sequence("lagging"))
        self.assertFalse(r["accepted"])
        self.assertTrue(r["transitions"][0]["static_pass"])
        self.assertTrue(all(not x["motion_pass"] for x in r["transitions"]))

    def test_flicker_and_no_motion_reject(self):
        r = gate(self.sequence("flicker"))
        self.assertFalse(r["transitions"][0]["static_pass"])
        self.assertFalse(gate(self.sequence("static"))["motion_observed"])

    def test_temporal_ghost_on_coverage_edge_is_not_a_clean_frame(self):
        clean = gate(self.sequence("silhouette"))
        self.assertTrue(clean["accepted"])
        self.assertTrue(all(x["coverage_edge_pass"] for x in clean["transitions"]))
        ghost = gate(self.sequence("ghost"))
        self.assertFalse(ghost["accepted"])
        self.assertTrue(all(x["motion_pass"] and not x["coverage_edge_pass"]
                            for x in ghost["transitions"]))

    def test_fractional_disocclusion_ghost_not_hidden_below_strong_edge_floor(self):
        clean = gate(self.sequence("faint_edge"))
        self.assertTrue(clean["accepted"])
        self.assertTrue(all(x["faint_coverage_edge_pass"] for x in clean["transitions"]))
        ghost = gate(self.sequence("faint_ghost"))
        self.assertFalse(ghost["accepted"])
        for x in ghost["transitions"]:
            self.assertTrue(x["static_pass"] and x["motion_pass"])
            self.assertIsNone(x["coverage_edge_pass"])
            self.assertEqual(x["faint_coverage_edge_pixels"], 48)
            self.assertGreater(x["candidate_faint_coverage_edge_rmse"], .19)
            self.assertLess(x["raw_faint_coverage_edge_rmse"], .06)
            self.assertFalse(x["faint_coverage_edge_pass"])

    def test_frozen_reflection_on_stable_fractional_surface_is_rejected(self):
        clean = gate(self.sequence("fractional_specular"))
        self.assertTrue(clean["accepted"])
        self.assertTrue(all(x["fractional_motion_pass"] for x in clean["transitions"]))
        ghost = gate(self.sequence("fractional_specular_frozen"))
        self.assertFalse(ghost["accepted"])
        for x in ghost["transitions"]:
            self.assertTrue(x["static_pass"] and x["motion_pass"])
            self.assertIsNone(x["coverage_edge_pass"])
            self.assertIsNone(x["faint_coverage_edge_pass"])
            self.assertEqual(x["fractional_motion_pixels"], 36)
            self.assertGreater(x["candidate_fractional_motion_rmse"], .20)
            self.assertLess(x["raw_fractional_motion_rmse"], .03)
            self.assertFalse(x["fractional_motion_pass"])

    def test_perpendicular_color_motion_is_rejected(self):
        r = gate(self.sequence("color"))
        self.assertFalse(r["accepted"])
        for x in r["transitions"]:
            self.assertTrue(x["static_pass"])
            self.assertAlmostEqual(x["motion_retention_p05"], 1., places=2)
            self.assertAlmostEqual(x["motion_retention_p95"], 1., places=2)
            self.assertGreater(x["orthogonal_motion_outlier_pixels"], 16)
            self.assertFalse(x["motion_pass"])

    def test_missing_coverage_match_is_not_absence_of_reference_edges(self):
        r = gate(self.sequence("incompatible"))
        self.assertFalse(r["accepted"])
        for x in r["transitions"]:
            self.assertTrue(x["motion_pass"])
            self.assertGreater(x["reference_coverage_edge_pixels"], 16)
            self.assertEqual(x["coverage_edge_pixels"], 0)
            self.assertFalse(x["coverage_edge_pass"])

    def test_camera_cut_is_not_scored_as_continuous_motion(self):
        undeclared = gate(self.sequence("cut"))
        self.assertFalse(undeclared["accepted"])
        self.assertFalse(undeclared["transitions"][3]["motion_pass"])
        declared = gate(self.sequence("cut", [4]))
        self.assertTrue(declared["accepted"])
        self.assertEqual(declared["declared_camera_cuts"], [4])
        self.assertEqual([x["frame"] for x in declared["transitions"]], [1,2,3,5,6,7])

    def test_cut_boundaries_cannot_hide_isolated_transitions(self):
        for cuts in ([1], [4,5], [4,4], [6], [True], [4.]):
            with self.subTest(cuts=cuts), self.assertRaisesRegex(ValueError, "camera cuts"):
                gate(self.sequence("cut", cuts))

    def test_invalid_frame_receipts_fail_before_decoding(self):
        m = self.root / "malformed.json"
        cases = [
            ('{"frames":[],"frames":null}', "duplicate manifest field"),
            ('{"frames":[null,null,null]}', "frame indices"),
            ('{"frames":[{"index":0,"raw":{"path":"x","sha256":"not a hash"}},0,0]}',
             "malformed frame source"),
            (' ' * (MAX_MANIFEST_BYTES + 1), "metadata bound"),
        ]
        for data, error in cases:
            with self.subTest(error=error):
                m.write_text(data)
                with self.assertRaisesRegex(ValueError, error):
                    gate(m)

    def test_cross_frame_cross_role_capture_reuse_refused_before_decode(self):
        for kind in ("same_path", "copied", "different_pin"):
            with self.subTest(kind=kind):
                m = self.sequence("preserved")
                manifest = json.loads(m.read_text())
                frames = manifest["frames"]
                source = frames[0]["derivative"].copy()
                if kind == "copied":
                    duplicate = self.root / "copied-derivative.exr"
                    duplicate.write_bytes((self.root / source["path"]).read_bytes())
                    source["path"] = duplicate.name
                if kind == "different_pin":
                    source["sha256"] = "0" * 64
                frames[-1]["reference"] = source
                m.write_text(json.dumps(manifest))
                (self.root / frames[0]["raw"]["path"]).unlink()
                with self.assertRaisesRegex(ValueError, "capture reused across clip roles"):
                    gate(m)

    def test_static_repetition_within_same_role_is_legal(self):
        m = self.sequence("static")
        manifest = json.loads(m.read_text())
        frames = manifest["frames"]
        self.assertEqual(frames[0]["reference"]["sha256"], frames[-1]["reference"]["sha256"])
        frames[-1]["reference"] = frames[0]["reference"]
        m.write_text(json.dumps(manifest))
        self.assertFalse(gate(m)["motion_observed"])

    def test_readback_uses_snapshot_even_if_path_changes_before_openexr(self):
        import check_denoise_quality as quality

        m = self.sequence("preserved")
        source = json.loads(m.read_text())["frames"][0]["raw"]
        path = self.root / source["path"]
        expected = quality.read(path)[0]
        real_open = quality.OpenEXR.File

        def change_path_then_decode(stream, **options):
            path.write_bytes(b"not an EXR")
            return real_open(stream, **options)

        with patch.object(quality.OpenEXR, "File", side_effect=change_path_then_decode):
            actual = read_pinned_frame(path, source["sha256"])[0]
        np.testing.assert_array_equal(expected, actual)

    def test_compressed_capture_has_separate_byte_bound(self):
        source = json.loads(self.sequence("preserved").read_text())["frames"][0]["raw"]
        with patch("check_denoise_temporal.MAX_FRAME_BYTES", 8):
            with self.assertRaisesRegex(ValueError, "compressed frame exceeds"):
                read_pinned_frame(self.root / source["path"], source["sha256"])

    def test_changed_alpha_and_content_are_refused(self):
        with self.assertRaisesRegex(ValueError, "alpha"):
            gate(self.sequence("alpha"))
        m = self.sequence("preserved")
        p = self.root / "4-raw.exr"
        p.write_bytes(p.read_bytes()+b"changed")
        with self.assertRaisesRegex(ValueError, "trusted"):
            gate(m)


if __name__ == "__main__":
    unittest.main()
