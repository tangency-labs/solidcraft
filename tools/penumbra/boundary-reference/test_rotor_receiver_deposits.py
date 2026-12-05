"""Small controls for native rotor receiver receipt checks."""
import math
from fractions import Fraction as Q
import unittest

from run_rotor_finite_first_through import BIN_SIDE, add_return_screen, cell, compare_bins, oracle, pack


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

    def test_reflected_branch_can_qualify_an_exactly_empty_forward_screen(self):
        zeros = [(0.,0.,0.,0.)] * BIN_SIDE**2
        got = compare_bins(zeros,zeros,reflected=True)
        self.assertEqual(got["native_single_reflection_w_per_w"],[0.,0.])
        altered = list(zeros)
        # Much smaller than the global flux tolerance is still false light.
        altered[21] = (1e-9,0.,0.,0.)
        with self.assertRaisesRegex(ValueError,"empty source bin"):
            compare_bins(zeros,altered,reflected=True)

    def test_analytic_slab_retains_internal_reflection_without_forward_flux(self):
        front = ((-2,-2,-2),(2,-2,-2),(-2,-2,2))
        rear = tuple((x,-1,z) for x,_,z in front[::-1])
        cfg = {"screen_y":1.,"screen_box":[-3.,3.,-3.,3.],"ior":1.5,"sigma":0.125}
        _, model, _ = pack([front,rear],cfg["ior"])
        sample = ((-.25,-4.,-.25),(0.,1.,0.),1.)
        straight = oracle(model,sample,cfg)
        reflected = oracle(model,sample,cfg,reflected=True)
        f = ((1-1.5)/(1+1.5))**2
        self.assertEqual(straight[0],5)
        self.assertEqual(straight[4],(Q(-1,4),1,Q(-1,4)))
        self.assertAlmostEqual(straight[5],(1-f)**2*math.exp(-0.125),places=14)
        self.assertEqual((reflected[0],reflected[5],reflected[6]),(4,0.,(0.,-1.,0.)))
        self.assertEqual(reflected[-1][:2],(0,1.))  # next real boundary is the entry face.
        self.assertAlmostEqual(reflected[-1][2],f,places=14)


    def test_return_detector_yields_analytic_positive_reflected_throughput(self):
        front = ((-2,-2,-2),(2,-2,-2),(-2,-2,2))
        rear = tuple((x,-1,z) for x,_,z in front[::-1])
        cfg = {"screen_y":1.,"screen_box":[-3.,3.,-3.,3.],"ior":1.5,"sigma":0.125,
               "panel_center": [0.,-4.,0.]}
        _, model, _ = pack([front,rear],cfg["ior"])
        returning = add_return_screen(cfg,[front,rear],-3.)
        sample = ((-.25,-4.,-.25),(0.,1.,0.),1.)
        reflected = oracle(model,sample,returning,reflected=True)
        f = ((1-1.5)/(1+1.5))**2
        self.assertEqual(reflected[0],5)
        self.assertEqual(reflected[4],(Q(-1,4),-3,Q(-1,4)))
        self.assertAlmostEqual(reflected[5],(1-f)**2*f*math.exp(-2*0.125),places=14)
        # Exact material entry/exit leg distances don't depend on the receiver.
        ordinary = oracle(model,sample,cfg,reflected=True)
        self.assertEqual(reflected[1:4],ordinary[1:4])
        self.assertEqual(reflected[-1],ordinary[-1])
        for bad in (-5.,-4.,-2.,0.,float("nan"),True):
            with self.assertRaises(ValueError):
                add_return_screen(cfg,[front,rear],bad)
