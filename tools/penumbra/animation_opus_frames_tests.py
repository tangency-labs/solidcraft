#!/usr/bin/env python3
"""Unit coverage for non-mutating storyboard lowering."""
import copy
import unittest

from animation_opus_frames import bind_frame, chassis_sampler, ordinary_image_request
from opus_release_gates import Refused


def saved():
    return dict(width=1280, height=720, mode="final", camera=dict(fov=.63, up="z", roll=.02),
                surfaces=[{"preserve": "PBR"}], coats=[{"preserve": "clearcoat"}],
                optics=[{"preserve": "glass"}],
                job=dict(method="gpu_path", options=dict(linear_exr=True, aging=[1, 2],
                    lighting=dict(area_lights=[dict(center=[1, 2, 3], radiance=[3, 5, 7],
                        u=[1, 0, 0], v=[0, 1, 0]), dict(center=[4, 5, 6], radiance=[4, 5, 8])],
                        punctual_lights=[dict(keep=True)]))))


class FrameTests(unittest.TestCase):
    def setUp(self):
        self.base = saved()
        self.snapshot = copy.deepcopy(self.base)
        self.clip = "ab" * 32
        self.row = (5, "detail", (0.05, 0.1, 110., 1., 2., 3.), 0, (5., 6., 7., 2.), None, None)
        self.chassis = chassis_sampler(-47.)
        self.car = [dict(definition="non-public-name")]
        self.rotor = [dict(definition="non-public-name-2")]

    def bind(self, row=None):
        return bind_frame(self.row if row is None else row, self.base, self.clip,
                          self.chassis, self.car, self.rotor)

    def test_uses_existing_inline_request_without_overwriting_other_scene_settings(self):
        f = self.bind()
        request = ordinary_image_request(f)
        self.assertEqual(set(request), {"settings", "experimental_executor", "replace"})
        self.assertIs(request["replace"], False)
        self.assertEqual(request["experimental_executor"], "penumbra")
        s = request["settings"]
        self.assertEqual((s["width"], s["height"]), (3840, 2160))
        self.assertEqual(s["camera"], dict(fov=.63, up="z", roll=.02, yaw=.05, pitch=.1,
                                           distance=110., target=[1.,2.,3.]))
        moved, untouched = s["job"]["options"]["lighting"]["area_lights"]
        self.assertEqual(moved, dict(center=[5.,6.,7.], radiance=[6.,10.,14.], u=[1,0,0], v=[0,1,0]))
        self.assertEqual(untouched, self.base["job"]["options"]["lighting"]["area_lights"][1])
        for k in ("surfaces", "coats", "optics"):
            self.assertEqual(s[k], self.base[k])
        self.assertEqual(s["job"]["options"]["aging"], self.base["job"]["options"]["aging"])
        self.assertEqual(s["job"]["options"]["lighting"]["punctual_lights"], [dict(keep=True)])
        self.assertEqual(self.base, self.snapshot)

    def test_seal_binds_frame_and_all_settings(self):
        f = self.bind()
        self.assertEqual(f, self.bind())
        self.assertEqual(f["time"], [5, 24])
        f["settings"]["job"]["options"]["lighting"]["punctual_lights"].clear()
        with self.assertRaisesRegex(Refused, "changed"):
            ordinary_image_request(f)
        nxt = self.bind((6, *self.row[1:]))
        self.assertNotEqual(nxt["sample"], self.bind()["sample"])

    def test_never_silently_submits_a_static_car_or_rotor(self):
        cp, pose = self.chassis(5)
        row = (*self.row[:5], cp, .8)
        f = self.bind(row)
        self.assertEqual([x["channel"] for x in f["occurrence_motion"]], ["vehicle", "rotor"])
        v, r = f["occurrence_motion"]
        self.assertEqual(v["pose"], pose)
        self.assertEqual(set(pose), {"position_mm", "forward", "lateral", "up"})
        self.assertEqual(r["phase_rad"], .8)
        with self.assertRaisesRegex(Refused, "staging"):
            ordinary_image_request(f)
        with self.assertRaisesRegex(Refused, "pose"):
            self.bind((*self.row[:5], (0.,0.,0.), .8))

    def test_refuses_wrong_light_and_unretained_master(self):
        with self.assertRaisesRegex(Refused, "light slot"):
            self.bind((*self.row[:3], 12, *self.row[4:]))
        self.base["job"]["options"]["linear_exr"] = False
        with self.assertRaisesRegex(Refused, "linear master"):
            self.bind()


if __name__ == "__main__":
    unittest.main()
