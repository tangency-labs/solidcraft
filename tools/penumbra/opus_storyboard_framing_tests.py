import unittest

from opus_release_gates import Refused
from opus_storyboard_framing import framing
from opus_storyboard_gate import SHOTS, plan_samples
from opus_vehicle_native_check import points


class CameraFraming(unittest.TestCase):
    def setUp(self):
        self.camera = dict(target=[0.,0.,20.],yaw=.2,pitch=.4,distance=3000.,
                           fov=1.2,roll=.03,up="z")
        rig = [{"center":[i,0,5]} for i in range(4)]
        roles = {a for _, _, anchors, *_ in SHOTS for a in anchors}
        boxes = {k:((i*10.,0.,0.),(i*10.+2.,4.,8.)) for i,k in enumerate(sorted(roles))}
        self.rows = plan_samples(self.camera,rig,boxes,-7.)
        self.groups = {role: points(*box) for role,box in boxes.items()}

    def test_all_projected_corners_fit_including_each_side_of_each_cut(self):
        out = framing(self.rows,self.camera,self.groups,-7.)
        self.assertTrue(out["all_frames_fit"])
        self.assertEqual(out["sampled_frames"],1440)
        self.assertTrue(all(s["start_fits"] and s["end_fits"] for s in out["shots"].values()))
        self.assertEqual(out["shots"]["car-follow"]["fitted_frames"],336)

    def test_checked_frame_count_alone_does_not_pass_wrong_framing(self):
        bad = self.groups | {"optical": points((89_999.,0.,0.),(90_000.,1.,1.))}
        out = framing(self.rows,self.camera,bad,-7.)
        self.assertFalse(out["all_frames_fit"])
        self.assertEqual(out["shots"]["optical-traverse"]["fitted_frames"],0)
        self.assertFalse(out["shots"]["optical-traverse"]["start_fits"])
        self.assertEqual(out["shots"]["material-sweep"]["fitted_frames"],240)

    def test_motion_track_must_replay_the_same_scene_route(self):
        rows = [r[:5]+((r[5][0]+1.,*r[5][1:]),)+r[6:]
                if r[5] is not None and r[1]!="car-follow" else r for r in self.rows]
        with self.assertRaisesRegex(Refused, "does not match route"):
            framing(rows,self.camera,self.groups,-7.)


if __name__ == "__main__":
    unittest.main()
