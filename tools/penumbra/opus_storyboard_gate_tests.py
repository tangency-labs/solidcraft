import json
import os
from pathlib import Path
import subprocess
import sys
import unittest

from opus_release_gates import Refused
from opus_storyboard_gate import (FPS, MESH_ROLES, SHOTS, analyze_timeline,
                                  classify_groups, plan_samples)


class StoryboardGate(unittest.TestCase):
    def setUp(self):
        self.camera = {"target":[0,0,20], "yaw":.2, "pitch":.4, "distance":1000., "fov":.62}
        self.rig = [{"center":[i,0,5],"radiance":[1,1,1]} for i in range(4)]
        self.boxes = {k:((i*10.,0.,0.),(i*10.+2.,4.,8.)) for i,k in enumerate(MESH_ROLES)}
        self.rows = plan_samples(self.camera,self.rig,self.boxes,-7.)

    def test_exact_native_target_coverage_and_no_render(self):
        result = analyze_timeline(self.rows)
        self.assertEqual(self.rows,plan_samples(self.camera,self.rig,self.boxes,-7.))
        self.assertEqual(result["frames_planned"], 60*FPS)
        self.assertEqual(result["cut_count"], 5)
        self.assertEqual(result["in_shot_frame_to_frame_motion_counts"],
                         {"camera":1434,"light":1434,"car":717,"rotor":597})
        self.assertFalse(result["render_launched"] or result["render_qualified"])

    def test_short_final_frame_and_unknown_role_are_refused(self):
        with self.assertRaisesRegex(Refused, "one finite minute"):
            analyze_timeline(self.rows[:-1])
        tiny = (SHOTS[0][:2]+(("unknown",),)+SHOTS[0][3:],)
        with self.assertRaisesRegex(Refused, "editorial anchor"):
            plan_samples(self.camera,self.rig,self.boxes,-7.,shots=tiny)

    def test_frozen_light_camera_vehicle_or_rotor_do_not_pass(self):
        controls = [("establish",2,"camera/light"),("establish",4,"camera/light"),
                    ("car-follow",5,"vehicle channel"),("rotor-detail",6,"rotor channel")]
        for label, ix, err in controls:
            with self.subTest(lane=ix):
                v = next(r[ix] for r in self.rows if r[1]==label)
                x = [r[:ix]+(v,)+r[ix+1:] if r[1]==label else r for r in self.rows]
                with self.assertRaisesRegex(Refused,err):
                    analyze_timeline(x)

    def test_in_shot_teleports_do_not_count_as_motion(self):
        for lane, delta, error in ((2, 1., "camera orbit"), (4, 100., "light position"),
                                   (5, 400., "vehicle channel")):
            with self.subTest(lane=lane):
                rows = self.rows.copy()
                r = rows[10]
                rows[10] = r[:lane] + ((r[lane][0]+delta,*r[lane][1:]),) + r[lane+1:]
                with self.assertRaisesRegex(Refused, error):
                    analyze_timeline(rows)

    def test_massaged_coverage_does_not_detach_camera_or_add_hidden_motion(self):
        rows = [r[:2]+((r[2][0],r[2][1],r[2][2],r[2][3]+i*.01,*r[2][4:]),)+r[3:]
                if r[1]=="car-follow" else r for i,r in enumerate(self.rows)]
        with self.assertRaisesRegex(Refused, "detached"):
            analyze_timeline(rows)
        rows = self.rows.copy()
        i = next(i for i,r in enumerate(rows) if r[1]=="material-sweep")
        r = rows[i]
        rows[i] = r[:5]+((0.,0.,0.),)+r[6:]
        with self.assertRaisesRegex(Refused, "unexpected or malformed vehicle"):
            analyze_timeline(rows)
        rows[i] = r
        rows[0],rows[1] = rows[1],rows[0]
        with self.assertRaisesRegex(Refused, "invalid frame"):
            analyze_timeline(rows)

    def test_camera_target_and_group_identity_must_exist(self):
        bad = self.camera | {"distance":0.0}
        with self.assertRaisesRegex(Refused,"invalid saved camera"):
            plan_samples(bad,self.rig,self.boxes,-7.)
        groups={i:{"name":"Opus V | "+name} for i,name in enumerate(MESH_ROLES)}
        self.assertEqual(set(classify_groups(groups)),set(MESH_ROLES))
        groups[30]={"name":"Opus V | vehicle"}
        with self.assertRaisesRegex(Refused,"ambiguous"):
            classify_groups(groups)


class NativeStagedReadbackCli(unittest.TestCase):
    @unittest.skipUnless(os.environ.get("PENUMBRA_STAGED_OPUS_TEST"),
                         "requires an authorized private staged Opus IV/V fixture")
    def test_story_and_framing_cli_read_actual_staged_rpc_array(self):
        root = Path(os.environ["PENUMBRA_STAGED_OPUS_TEST"])
        args = [str(root/name) for name in ("original-inventory.json", "candidate.sc", "native-readback.json")]
        for entry, result_key in (("opus_storyboard_gate.py", "storyboard"),
                                  ("opus_storyboard_framing.py", "all_frames_fit")):
            with self.subTest(entry=entry):
                command = [sys.executable, str(Path(__file__).with_name(entry)), *args]
                result = subprocess.run(command, capture_output=True, timeout=30)
                self.assertEqual(result.returncode,0,result.stderr.decode())
                decoded = json.loads(result.stdout)
                if result_key == "storyboard":
                    self.assertEqual(decoded[result_key]["frames_planned"], 60*FPS)
                    self.assertFalse(decoded[result_key]["render_qualified"])
                else:
                    self.assertTrue(decoded[result_key])
                    self.assertEqual(decoded["sampled_frames"], 60*FPS)


if __name__ == "__main__":
    unittest.main()
