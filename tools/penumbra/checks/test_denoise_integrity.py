"""On-disk synthetic EXR tests for the conservative preservation audit."""
from pathlib import Path
import tempfile
import unittest

import numpy as np

from check_denoise_integrity import audit, protected_masks
from check_denoise_quality import digest
from test_denoise_quality import exr


class IntegrityTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.raw = Path(tmp.name) / "raw.exr"
        self.dst = Path(tmp.name) / "derivative.exr"
        self.alpha = np.ones((8, 8), np.float32)
        self.alpha[0, 0] = 0
        self.alpha[0, 1] = .5
        self.rgb = np.ones((8, 8, 3), np.float32) * .1
        self.rgb[0, 0] = 0
        self.rgb[6, 6] = 3
        self.filtered = self.rgb.copy()
        self.filtered[4, 4] -= .01
        exr(self.raw, self.rgb, self.alpha)

    def test_change_in_safe_region_is_not_reference_qualification(self):
        exr(self.dst, self.filtered, self.alpha)
        report = audit(self.raw, self.dst, digest(self.raw), digest(self.dst))
        self.assertTrue(report["preservation_passed"])
        self.assertEqual(report["metrics"]["changed_rgb_pixels"], 1)
        self.assertIn("not independent reference accuracy", report["qualification"])

    def test_protects_silhouette_without_wrapping(self):
        coverage, _ = protected_masks(self.rgb, self.alpha)
        self.assertTrue(coverage[0, 2] and coverage[1, 1])
        self.assertFalse(coverage[1, 2] or coverage[-1, 0] or coverage[0, -1])
        self.filtered[1, 1] = .89
        exr(self.dst, self.filtered, self.alpha)
        self.assertFalse(audit(self.raw, self.dst)["checks"]["protected_coverage_exact"])

    def test_protects_both_endpoints_of_hdr_edge(self):
        _, edges = protected_masks(self.rgb, self.alpha)
        self.assertTrue(edges[6, 6] and edges[6, 7] and edges[5, 6])
        self.filtered[6, 7, 0] += .01
        exr(self.dst, self.filtered, self.alpha)
        self.assertFalse(audit(self.raw, self.dst)["checks"]["protected_high_contrast_exact"])

    def test_finite_hdr_peak_is_classified_as_an_edge(self):
        self.rgb[4, 4] = np.finfo(np.float32).max
        with np.errstate(over="raise", invalid="raise"):
            _, edges = protected_masks(self.rgb, self.alpha)
        self.assertTrue(edges[4, 4] and edges[4, 5])

    def test_alpha_change_and_background_leak_rejected(self):
        changed_alpha = self.alpha.copy()
        changed_alpha[0, 1] = .8
        self.filtered[0, 0, 0] = .2
        exr(self.dst, self.filtered, changed_alpha)
        checks = audit(self.raw, self.dst)["checks"]
        self.assertFalse(checks["alpha_exact"])
        self.assertFalse(checks["zero_alpha_black"])

    def test_bit_identity_distinguishes_signed_zero(self):
        changed_alpha = self.alpha.copy()
        changed_alpha[0, 0] = -0.0
        self.filtered[0, 0, 0] = -0.0
        exr(self.dst, self.filtered, changed_alpha)
        checks = audit(self.raw, self.dst)["checks"]
        self.assertFalse(checks["alpha_exact"])
        self.assertFalse(checks["protected_coverage_exact"])
        self.assertTrue(checks["zero_alpha_black"])

    def test_refuses_no_op_and_untrusted_derivative(self):
        exr(self.dst, self.rgb, self.alpha)
        self.assertFalse(audit(self.raw, self.dst)["preservation_passed"])
        with self.assertRaisesRegex(ValueError, "trusted SHA"):
            audit(self.raw, self.dst, derivative_sha256="0" * 64)

    def test_refuses_different_color_declaration(self):
        exr(self.dst, self.filtered, self.alpha, pixelAspectRatio=2.)
        with self.assertRaisesRegex(ValueError, "pixelAspectRatio mismatch"):
            audit(self.raw, self.dst)


if __name__ == "__main__":
    unittest.main()
