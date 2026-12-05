import unittest

import opus_v_vehicle as vehicle
from opus_release_gates import Refused
from opus_vehicle_join_clearance import clearance


class Clearance(unittest.TestCase):
    def test_exact_translation_bound_subtracted_from_sampled_clearance(self):
        for layout in ("perimeter","overhead"):
            r=clearance(vehicle.circuit(layout),12.5)
            self.assertAlmostEqual(r["conservative_corrected_sampled_gap_lower_mm"]+
                                   r["global_translation_bound_mm"],12.5)
            self.assertGreater(r["conservative_corrected_sampled_gap_lower_mm"],11.3)
            self.assertLess(r["sampled_local_up_delta_mm"],.059)
            self.assertEqual(r["sampled_local_lateral_delta_mm"],0.)
            self.assertFalse(r["spring_or_tire_contact_qualified"])
            self.assertFalse(r["continuous_collision_qualified"])

    def test_absence_of_baseline_or_inadequate_room_refuses_correction(self):
        route=vehicle.circuit()
        with self.assertRaisesRegex(Refused,"invalid authored baseline"):
            clearance(route,float("nan"))
        with self.assertRaisesRegex(Refused,"guard clearance"):
            clearance(route,4.)


if __name__=="__main__":
    unittest.main()
