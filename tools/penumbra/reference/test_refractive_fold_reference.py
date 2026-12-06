import unittest
from math import fsum

from refractive_fold_reference import (
    APERTURE, STOP, Y_SCREEN, Y_STOP, analytic_weight, angular, branches,
    forward, inverse, trace,
)


class FiniteSourceRefractiveFoldTests(unittest.TestCase):
    def test_independent_snell_geometry_and_weight(self):
        for s in (-.16, -.09, 0, .057, .16):
            for i in range(-95, 96):
                b = i/100
                x, stop_x, w = forward(b, s)
                self.assertAlmostEqual(x, angular(b, s, Y_SCREEN)[0], places=12)
                self.assertAlmostEqual(stop_x, angular(b, s, Y_STOP)[0], places=12)
                self.assertAlmostEqual(w, analytic_weight(b), places=12)
                self.assertGreater(w, 0.0)
                self.assertLess(w, 1.0)

    def test_two_separated_folds_and_derivative(self):
        for s in (-.16, 0, .16):
            _, lo, hi, _ = branches(s, Y_SCREEN, 192)
            self.assertLess(lo, 0)
            self.assertGreater(hi, 0)
            self.assertGreater(hi-lo, 1)
            for x in (-.9, -.31, 0, .31, .9):
                slope = (angular(x+1e-6, s, Y_SCREEN)[0] -
                         angular(x-1e-6, s, Y_SCREEN)[0])/2e-6
                self.assertAlmostEqual(slope, angular(x, s, Y_SCREEN)[1], places=7)

    def test_flux_ledger_and_occlusion(self):
        open_ = inverse(37, 8, occult=False)
        closed = inverse(37, 8)
        self.assertAlmostEqual(open_.blocked, 0)
        self.assertAlmostEqual(fsum(closed.bins)+closed.blocked,
                               fsum(open_.bins), places=9)
        self.assertAlmostEqual(fsum(closed.bins)+closed.blocked+closed.outside+
                               closed.non_family, 1, places=12)
        self.assertGreater(closed.blocked, .06)
        self.assertLess(closed.blocked, .08)

    def test_forward_bins_and_missed_branch(self):
        inv = inverse(73, 24)
        fwd = trace(73, 24, 8192)
        refined = inverse(73, 24, steps=768)
        central = inverse(73, 24, central_only=True)
        for a,b,c in zip(inv.bins,fwd.bins,refined.bins):
            self.assertLess(abs(a-b), 4e-5)
            self.assertAlmostEqual(a,c,places=11)
        self.assertLess(abs(inv.blocked-fwd.blocked), 2e-5)
        missing = 1-fsum(central.bins)/fsum(inv.bins)
        self.assertTrue(.38 < missing < .41)

    def test_blade_boundary_and_invalid_inputs(self):
        self.assertEqual(APERTURE, .95)
        self.assertTrue(STOP[0] < STOP[1])
        for fn, args in [(inverse, (0, 3)), (inverse, (37, 0)),
                         (trace, (37, 8, 0)), (trace, (37, 257, 32))]:
            with self.assertRaises(ValueError):
                fn(*args)


if __name__ == "__main__":
    unittest.main()
