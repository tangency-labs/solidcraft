"""Small controls for native rotor receiver receipt checks."""
import math
import unittest

from run_rotor_finite_first_through import BIN_SIDE, cell, compare_bins


class DepositTests(unittest.TestCase):
    def setUp(self):
        self.cpu = [(0.,0.,0.,0.)] * BIN_SIDE**2
        self.cpu[17] = (.25, 0., 1., 0.)
        self.cpu[37] = (0., .125, 0., 1.)
        self.native = list(self.cpu)

    def test_counts_flux_and_panel_identity(self):
        result = compare_bins(self.cpu, self.native)
        self.assertEqual(result["native_first_through_w_per_w"], [.25, .125])
        self.assertEqual(result["maximum_bin_w_error"], 0.)
        # Preserves total power and total event count; wrong source must fail.
        self.native[17], self.native[37] = self.native[37], self.native[17]
        with self.assertRaisesRegex(ValueError, "bin count"):
            compare_bins(self.cpu, self.native)

    def test_invalid_flux_and_missing_region_fail_closed(self):
        self.native[17] = (math.nan,0.,1.,0.)
        with self.assertRaisesRegex(ValueError, "bin count"):
            compare_bins(self.cpu, self.native)
        self.native[17] = (0.26,0.,1.,0.)
        with self.assertRaisesRegex(ValueError, "receiver flux"):
            compare_bins(self.cpu, self.native)
        with self.assertRaisesRegex(ValueError, "ledger length"):
            compare_bins(self.cpu, self.native[:-1])

    def test_half_open_receiver(self):
        cfg = {"screen_box": [0.,16.,0.,16.]}
        self.assertEqual(cell((0.,2.,0.),cfg),0)
        self.assertEqual(cell((15.99,2.,15.99),cfg),255)
        for point in [(16.,2.,0.), (0.,2.,16.), (-.001,2.,0.)]:
            with self.assertRaisesRegex(ValueError, "outside"):
                cell(point,cfg)
