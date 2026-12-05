import math
import struct
import unittest

from contact_conductor_reference import (BANDS_UM, TEST_REFERENCE, TI_REFERENCE,
                                         _interpolate, contact_planes)
from run_native_owned_grid import controlled_rough_draw


class ContactConductorTests(unittest.TestCase):
    def test_exact_tabulation_point_and_rgb_lane_order(self):
        self.assertEqual(_interpolate(.496, ((.471,2.32,3.10),(.496,2.36,3.19))), (2.36,3.19))
        n1,n2,n3,alpha,k1,k2,k3,spare = struct.unpack("<8f",contact_planes(TI_REFERENCE,.53))
        self.assertGreater(BANDS_UM[0],BANDS_UM[1])
        self.assertGreater(BANDS_UM[1],BANDS_UM[2])
        self.assertGreater(n1,n2); self.assertGreater(n2,n3)
        self.assertGreater(k1,k2); self.assertGreater(k2,k3)
        self.assertAlmostEqual(alpha,.53**2)
        self.assertEqual(spare,0.)

    def test_source_reference_is_explicit_and_never_extrapolates(self):
        for label, rough in (("named titanium prop",.53),(TI_REFERENCE,math.nan),(TI_REFERENCE,.04)):
            with self.assertRaises(ValueError):
                contact_planes(label,rough)
        with self.assertRaises(ValueError):
            _interpolate(.7,((.471,2.32,3.10),(.496,2.36,3.19)))

    def test_titanium_and_control_keep_direction_but_change_returned_energy(self):
        samples = []
        for label in (TI_REFERENCE,TEST_REFERENCE):
            m = struct.unpack("<8f",contact_planes(label,.53))
            samples.append(controlled_rough_draw((.6,0.,-.8),(0.,0.,1.),4,1.54,m[3],m[:3],m[4:7]))
        self.assertIsNotNone(samples[0][1])
        self.assertTrue((samples[0][1]==samples[1][1]).all())
        self.assertGreater(max(abs(x-y) for x,y in zip(samples[0][2],samples[1][2],strict=True)),.05)
