import unittest

import opus_v_vehicle as vehicle
from opus_vehicle_join_reference import configure, report
from opus_release_gates import Refused


class JoinReference(unittest.TestCase):
    def test_local_join_and_invariant_ballistic_trajectory(self):
        for layout in ("perimeter","overhead"):
            route=vehicle.circuit(layout)
            r=report(route)
            self.assertTrue(all(150 < x < 200 for x in r["raw_velocity_delta_mm_s"]))
            self.assertLess(max(r["corrected_velocity_delta_mm_s"]),.015)
            start,end,raw,corrected,bound=configure(route)
            self.assertLess(bound,1.2)
            for i in range(101):
                t=start+(end-start)*i/100
                self.assertEqual(raw(t),corrected(t))
            for anchor in (start-.05,end):
                for i in range(101):
                    t=anchor+.05*i/100
                    self.assertLessEqual(vehicle.magnitude(vehicle.sub(raw(t),corrected(t))),bound+1e-9)
            self.assertEqual(raw(start-.051),corrected(start-.051))
            self.assertEqual(raw(end+.051),corrected(end+.051))

    def test_window_cannot_change_nonneighboring_geometry(self):
        with self.assertRaisesRegex(Refused,"neighboring ramps"):
            configure(vehicle.circuit(),.5)


if __name__=="__main__":
    unittest.main()
