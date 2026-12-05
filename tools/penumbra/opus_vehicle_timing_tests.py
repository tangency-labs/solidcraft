import unittest

from opus_release_gates import Refused
from opus_vehicle_timing import timing
import opus_v_vehicle as vehicle


class VehicleTiming(unittest.TestCase):
    def test_native_script_timing_in_both_layouts(self):
        for layout in ("perimeter","overhead"):
            with self.subTest(layout=layout):
                r=timing(vehicle.circuit(layout))
                self.assertEqual(r["guaranteed_airborne_samples"],2)
                self.assertEqual(r["sampled_inverted_frames"],{"loop_copper":2,"loop_violet":3})
                self.assertLess(r["gravity_residual_mm_s2"],1e-7)
                self.assertTrue(all(185 < x < 195 for x in r["estimated_boundary_velocity_delta_mm_s"]))

    def test_undersampled_jump_or_changed_ballistic_duration_refuse(self):
        with self.assertRaisesRegex(Refused, "airborne editorial"):
            timing(vehicle.circuit(),12)
        route=vehicle.circuit()
        next(s for s in route if s.airborne).duration *= 1.1
        with self.assertRaisesRegex(Refused, "acceleration mismatch"):
            timing(route)

    def test_slow_motion_is_not_a_substitute_for_missing_inversion(self):
        route=vehicle.circuit()
        next(s for s in route if s.phase=="loop_copper").phase="false_loop"
        with self.assertRaisesRegex(Refused, "missing intended loop"):
            timing(route,60)


if __name__=="__main__":
    unittest.main()
