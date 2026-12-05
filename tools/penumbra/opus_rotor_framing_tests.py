import unittest

from opus_release_gates import Refused
from opus_rotor_framing import envelope, rotor_framing
from opus_storyboard_gate import SHOTS, plan_samples
from opus_vehicle_native_check import points


def body(name,a,b):
    return {"name":name,"bounds":{"min":a,"max":b}}


class RotorFraming(unittest.TestCase):
    def test_swept_box_anchors_to_pedestal_and_refuses_moved_mesh(self):
        station=[body("fixture: Stationary pedestal",(-36.,-36.,.1),(36.,36.,7.9))]
        station += [body("moving-"+str(i),(-47.5,-47.5,0.),(47.5,47.5,50.)) for i in range(24)]
        box=envelope(station)
        self.assertAlmostEqual(max(p[2] for p in box),50.2)
        self.assertAlmostEqual(max(p[0] for p in box),47.6)
        station[5]["bounds"]["max"]=(47.5,47.5,50.3)
        with self.assertRaisesRegex(Refused,"outside"):
            envelope(station)

    def test_three_phase_shots_fit_and_large_box_fails(self):
        camera=dict(target=[0.,0.,20.],yaw=.2,pitch=.4,distance=3000.,
                    fov=1.2,roll=.03,up="z")
        rig=[{"center":[i,0,5]} for i in range(4)]
        roles={a for _,_,anchors,*_ in SHOTS for a in anchors}
        boxes={k:((-50.+i,-50.,0.),(50.+i,50.,50.)) for i,k in enumerate(sorted(roles))}
        rows=plan_samples(camera,rig,boxes,-7.)
        r=rotor_framing(rows,camera,points((-10.,-10.,10.),(10.,10.,20.)))
        self.assertTrue(r["fits"])
        self.assertEqual(r["timed_phase_frames"],600)
        r=rotor_framing(rows,camera,points((50_000.,0.,0.),(50_002.,2.,1.)))
        self.assertFalse(r["fits"])


if __name__=="__main__":
    unittest.main()
