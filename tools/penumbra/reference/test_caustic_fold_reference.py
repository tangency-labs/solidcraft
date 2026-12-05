import math
import unittest

from caustic_fold_reference import FoldMirror, evaluate


class FoldReference(unittest.TestCase):
    def setUp(self):
        self.mirror = FoldMirror()

    def test_cartesian_reflection_agrees_with_angular_intercept(self):
        m = self.mirror
        for i in range(201):
            theta = m.half_angle * (2 * i / 200 - 1)
            self.assertAlmostEqual(m.intercept(theta), m.forward_intercept(math.sin(theta)), places=14)

    def test_three_distinct_paths_reach_receiver_center(self):
        m = self.mirror
        roots = [m.inverse(m.intercept, 0.0, *branch) for branch in m.branches()]
        self.assertLess(roots[0], -0.5)
        self.assertAlmostEqual(roots[1], 0.0, places=14)
        self.assertGreater(roots[2], 0.5)
        for root in roots:
            self.assertAlmostEqual(m.forward_intercept(math.sin(root)), 0.0, places=14)

    def test_branch_order_invariance_and_split_receiver(self):
        m = self.mirror
        branches = m.branches()
        edges = [-0.24, -0.04, 0.0, 0.04, 0.24]
        flux = m.pull_flux(edges, branches)
        reversed_flux = m.pull_flux(edges, reversed(branches))
        for a, b, c in zip(flux, reversed_flux, reversed(flux)):
            self.assertAlmostEqual(a, b, places=15)
            self.assertAlmostEqual(a, c, places=14)
        wide = m.pull_flux([edges[0], edges[-1]], branches)[0]
        self.assertAlmostEqual(wide, math.fsum(flux), places=15)

    def test_integrated_fold_is_finite_and_stays_accurate(self):
        m = self.mirror
        middle = m.branches()[1]
        peak = m.intercept(middle[1])
        # Include the caustic itself and an entirely unreachable bin.
        local = m.pull_flux([peak - 1e-6, peak, peak + 1e-6], m.branches()[1:])
        self.assertTrue(math.isfinite(local[0]) and local[0] > 1e-4)
        self.assertLess(local[1], 1e-12)

    def test_forward_reference_bounds_and_detects_one_root_bias(self):
        n = 65536
        result = evaluate(127, n)
        self.assertEqual(result["forward_outside_receiver"], 0)
        self.assertAlmostEqual(result["all_branches_flux"], 1.0, places=14)
        # Each of at most three preimage intervals has a quadrature
        # count error of at most one uniformly spaced aperture sample.
        self.assertLess(result["all_branches_vs_forward_max_bin_abs"], 3 / n)
        self.assertGreater(result["one_branch_missing_fraction"], 1 / 3)

    def test_invalid_quadrature_sizes_refuse(self):
        for bins, rays in [(0, 16), (4, 0), (3.5, 16)]:
            with self.assertRaises((ValueError, TypeError)):
                evaluate(bins, rays)


if __name__ == "__main__":
    unittest.main()
