import math
import unittest

from opus_release_gates import Refused
from opus_vehicle_native_check import bounds, box, car, gap, plane, points


class CameraAndEnvelopes(unittest.TestCase):
    def setUp(self):
        self.camera = {"up":"z", "yaw":0., "pitch":0., "roll":0., "distance":100.,
                       "fov":math.pi/2, "target":[0.,0.,0.]}

    def test_center_right_and_up_of_perspective_frame(self):
        project=plane(self.camera,(200,100))
        self.assertEqual(project((0,0,0)), (0.,0.))
        x,y=project((200,0,100))
        self.assertAlmostEqual(x,1.)
        self.assertAlmostEqual(y,1.)
        self.assertGreater(project((201,0,0))[0],1.)

    def test_rolled_pose_and_bad_eye_frames(self):
        project=plane(self.camera|{"roll":math.pi/2},(100,100))
        x,y=project((200,0,0))
        self.assertAlmostEqual(x,0.)
        self.assertAlmostEqual(y,-2.)
        with self.assertRaisesRegex(Refused,"eye plane"):
            project((0,-100,0))
        with self.assertRaisesRegex(Refused,"camera frame"):
            plane(self.camera|{"up":"y"},(100,100))

    def test_envelope_gap_includes_shift_and_pad(self):
        frame={"position_mm":(0,0,0), "up":(0,0,1), "forward":(1,0,0)}
        a=car(frame,(0,0,0));b=car(frame,(4,0,0))
        combined=box(a+b,2.)
        self.assertEqual(combined,([-48.,-32.,-24.],[52.,32.,29.]))
        self.assertEqual(gap(combined, ((58,-1,-1),(60,1,1))),6.)
        self.assertEqual(len(set(points(*combined))),8)
        with self.assertRaises(Refused):
            bounds({"bounds":{"min":(0,0,1),"max":(1,1,0)}})


if __name__ == "__main__":
    unittest.main()
