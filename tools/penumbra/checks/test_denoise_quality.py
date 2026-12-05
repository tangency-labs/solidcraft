"""Deterministic on-disk EXR integration tests for the Penumbra denoise gate."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import numpy as np
import OpenEXR


GATE = Path(__file__).with_name("check_denoise_quality.py")


def exr(path, rgb, alpha, comment="", **metadata):
    channels = {n: np.ascontiguousarray(rgb[..., i], dtype=np.float32) for i, n in enumerate("RGB")}
    if alpha is not None:
        channels["A"] = np.ascontiguousarray(alpha, dtype=np.float32)
    OpenEXR.File({"type": OpenEXR.scanlineimage, "compression": OpenEXR.ZIP_COMPRESSION,
                  "comments": comment, **metadata}, channels, num_threads=1).write(str(path))


class GateTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.raw, self.filtered, self.ref = (self.root / (k + ".exr") for k in ("raw", "filtered", "ref"))
        shape = (96, 128)
        self.alpha = np.ones(shape, np.float32)
        self.alpha[:, :8] = 0
        self.clean = np.broadcast_to(np.array([.30, .65, .21], np.float32), shape + (3,)).copy()
        self.clean[32:64, 20:90, :] = [.95, .15, .55]
        self.clean[self.alpha == 0] = 0
        rng = np.random.default_rng(42)
        self.noise = rng.normal(0, .20, shape + (3,)).astype(np.float32)
        self.noise[self.alpha == 0] = 0
        exr(self.raw, self.clean + self.noise, self.alpha, "synthetic raw")
        exr(self.ref, self.clean, self.alpha, "synthetic independent truth")
        self.master_pin = hashlib.sha256(self.raw.read_bytes()).hexdigest()

    def gate(self, *args, filtered=None, reference=None, code=0):
        before = self.raw.read_bytes()
        p = subprocess.run([sys.executable, str(GATE), str(self.raw),
                            str(filtered or self.filtered), str(reference or self.ref), *args],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(p.returncode, code, p.stdout + p.stderr)
        self.assertEqual(before, self.raw.read_bytes())
        return json.loads(p.stdout)

    def test_passes_clean_edges_and_pinned_master(self):
        exr(self.filtered, self.clean + self.noise*.03, self.alpha, "accepted synthetic derivative")
        r = self.gate("--raw-sha256", self.master_pin)
        self.assertTrue(r["accepted"])
        self.assertGreater(r["metrics"]["relative_rmse_gain"], .95)
        self.assertEqual(r["input_sha256"], r["after_sha256"])

    def test_blur_fails_despite_lower_rmse(self):
        c = self.clean.copy()
        c[:, 1:-1] = (self.clean[:, :-2] + 2*self.clean[:, 1:-1] + self.clean[:, 2:])/4
        c[self.alpha == 0] = 0
        exr(self.filtered, c, self.alpha)
        r = self.gate(code=1)
        self.assertTrue(r["checks"]["rmse_improved"])
        self.assertFalse(r["checks"]["hard_edge_retained"])

    def test_false_color_passes_signed_projection_but_fails_orthogonal_gate(self):
        c = self.clean.copy()
        true_edge = self.clean[40, 30].astype(np.float64) - self.clean[40, 15]
        perpendicular = np.array([-true_edge[1], true_edge[0], 0])
        perpendicular *= .65 * np.linalg.norm(true_edge) / np.linalg.norm(perpendicular)
        c[32:64, 20:90] += perpendicular
        exr(self.filtered, c, self.alpha, "synthetic orthogonal false color")
        r = self.gate(code=1)
        self.assertTrue(r["checks"]["rmse_improved"])
        self.assertTrue(r["checks"]["hard_edge_retained"])
        self.assertTrue(r["checks"]["no_hard_edge_overshoot"])
        self.assertAlmostEqual(r["metrics"]["signed_edge_retention_p05"], 1.)
        self.assertAlmostEqual(r["metrics"]["signed_edge_retention_p95"], 1.)
        self.assertGreater(r["metrics"]["orthogonal_edge_outlier_pairs"], 32)
        self.assertFalse(r["checks"]["no_orthogonal_edge_artifact"])
        self.assertTrue(self.gate("--max-orthogonal-edge-error", "1.0")["accepted"])

    def test_orthogonal_threshold_rejects_nonfinite_and_nonpositive_values(self):
        exr(self.filtered, self.clean + self.noise*.03, self.alpha)
        for value in ("nan", "0", "1.5"):
            with self.subTest(value=value):
                r = self.gate("--max-orthogonal-edge-error", value, code=2)
                self.assertIn("invalid quality thresholds", r["input_error"])

    def test_extreme_finite_edge_floors_do_not_add_zero_gradient_pairs(self):
        exr(self.filtered, self.clean + self.noise*.03, self.alpha)
        ordinary = self.gate()
        tiny = self.gate("--edge-floor", "1e-320")
        self.assertEqual(tiny["metrics"]["reference_hard_edge_pairs"],
                         ordinary["metrics"]["reference_hard_edge_pairs"])
        huge = self.gate("--edge-floor", "1e300", code=1)
        self.assertEqual(huge["metrics"]["reference_hard_edge_pairs"], 0)
        self.assertFalse(huge["checks"]["edges_sufficient"])

    def test_alpha_change_and_leak_fail_even_if_clean_rgb(self):
        a = self.alpha.copy()
        a[19, 20] = .9
        c = self.clean.copy()
        c[0, 0, 1] = .00001
        exr(self.filtered, c, a)
        r = self.gate(code=1)
        self.assertFalse(r["checks"]["alpha_exact"])
        self.assertFalse(r["checks"]["masters_and_derivative_zero_alpha_black"])
        self.assertEqual(r["metrics"]["derivative_zero_alpha_leak_pixels"], 1)

    def test_noise_without_improvement_fails(self):
        exr(self.filtered, self.clean + self.noise, self.alpha, "no improvement")
        self.assertFalse(self.gate(code=1)["checks"]["rmse_improved"])

    def test_distinct_inputs_and_external_pins(self):
        exr(self.filtered, self.clean, self.alpha)
        self.assertIn("distinct", self.gate(filtered=self.raw, code=2)["input_error"])
        self.assertIn("trusted capture", self.gate("--raw-sha256", "0"*64, code=2)["input_error"])
        self.assertIn("not independent", self.gate(reference=self.copy_ref(), code=2)["input_error"])

    def copy_ref(self):
        dst = self.root / "copy.exr"
        dst.write_bytes(self.filtered.read_bytes())
        return dst

    def test_one_missing_color_declaration_cannot_certify_a_derivative(self):
        exr(self.filtered, self.clean + self.noise*.03, self.alpha,
            chromaticities=(.64, .33, .30, .60, .15, .06, .3127, .3290))
        self.assertIn("metadata presence differs", self.gate(code=2)["input_error"])

    def test_flat_reference_is_inconclusive(self):
        plane = np.broadcast_to(np.array([.3, .4, .5], np.float32), self.clean.shape).copy()
        plane[self.alpha == 0] = 0
        exr(self.ref, plane, self.alpha, "flat independent truth")
        exr(self.filtered, plane, self.alpha, "flat derivative")
        self.assertFalse(self.gate(code=1)["checks"]["edges_sufficient"])

    def test_rejects_mismatched_windows_missing_alpha_and_nan(self):
        exr(self.filtered, self.clean[:-1], self.alpha[:-1])
        self.assertIn("windows", self.gate(code=2)["input_error"])
        exr(self.filtered, self.clean, None)
        self.assertIn("required", self.gate(code=2)["input_error"])
        c = self.clean.copy()
        c[20, 20, 1] = float("nan")
        exr(self.filtered, c, self.alpha)
        self.assertIn("invalid G", self.gate(code=2)["input_error"])


if __name__ == "__main__":
    unittest.main()
