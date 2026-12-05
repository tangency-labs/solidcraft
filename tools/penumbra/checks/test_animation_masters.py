import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from check_animation_masters import audit
from test_hires import fixture


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


class AnimationMasterLedger(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.ledger = self.root / "clip.json"
        frames = []
        for i in range(3):
            path = fixture(self.root / f"frame-{i:04d}.exr", color=True, blue=[0., i + .5])
            frames.append({"index": i, "pose_sha256": f"{i:064x}", "exr_sha256": digest(path)})
        self.data = dict(schema=1, scene_sha256="b" * 64, width=2, height=2, fps=24,
                         frame_count=3, frames=frames)

    def verify(self, trusted=None, **options):
        self.ledger.write_text(json.dumps(self.data))
        return audit(self.ledger, trusted or digest(self.ledger), self.root, **options)

    def test_completed_sequence_does_not_claim_pose_execution_or_quality(self):
        result = self.verify()
        self.assertEqual(result["raw_frames_verified"], 3)
        self.assertFalse(result["temporal_quality_verified"])
        self.assertFalse(result["native_pose_execution_verified"])

    def test_untrusted_or_swapped_frame_rejected(self):
        with self.assertRaisesRegex(ValueError, "authorized pin"):
            self.verify("0" * 64)
        p0, p1 = (self.root / f"frame-{i:04d}.exr" for i in range(2))
        tmp = p0.read_bytes()
        p0.write_bytes(p1.read_bytes())
        p1.write_bytes(tmp)
        with self.assertRaisesRegex(ValueError, "trusted SHA"):
            self.verify()

    def test_drop_extra_and_out_of_order_rejected(self):
        extra = self.root / "frame-0003.exr"
        extra.touch()
        with self.assertRaisesRegex(ValueError, "unexpected"):
            self.verify()
        extra.unlink()
        self.data["frames"].reverse()
        with self.assertRaisesRegex(ValueError, "reordered"):
            self.verify()
        self.data["frames"].reverse()
        (self.root / "frame-0001.exr").unlink()
        with self.assertRaisesRegex(ValueError, "missing"):
            self.verify()

    def test_wrong_shape_and_non_integer_timeline_refused(self):
        self.data["fps"] = True
        with self.assertRaisesRegex(ValueError, "timeline"):
            self.verify()
        self.data["fps"] = 24
        self.data["width"] = 3
        with self.assertRaisesRegex(ValueError, "requested size"):
            self.verify()

    def test_frame_alias_not_accepted(self):
        p = self.root / "frame-0000.exr"
        target = self.root / "actual.bin"
        p.rename(target)
        p.symlink_to(target)
        with self.assertRaisesRegex(ValueError, "symbolic"):
            self.verify()

    def test_independent_plan_is_bound_before_filtering_any_frames(self):
        plan = dict(self.data)
        plan["poses"] = [f["pose_sha256"] for f in plan.pop("frames")]
        source = self.root / "plan.json"
        source.write_text(json.dumps(plan))
        options = dict(pose_plan=source, pose_plan_pin=digest(source))
        outcome = self.verify(**options)
        self.assertTrue(outcome["independent_pose_plan_matched"])
        self.assertFalse(outcome["native_pose_execution_verified"])
        self.data["frames"][1]["pose_sha256"] = "a" * 64
        with self.assertRaisesRegex(ValueError, "ordered pose plan"):
            self.verify(**options)
        plan["poses"][1] = "a" * 64
        source.write_text(json.dumps(plan))
        with self.assertRaisesRegex(ValueError, "authorized pin"):
            self.verify(**options)
        with self.assertRaisesRegex(ValueError, "paired"):
            self.verify(pose_plan=source)

    def test_same_pose_order_cannot_relabel_the_scene(self):
        plan = dict(self.data)
        plan["poses"] = [f["pose_sha256"] for f in plan.pop("frames")]
        plan["scene_sha256"] = "0" * 64
        source = self.root / "plan.json"
        source.write_text(json.dumps(plan))
        with self.assertRaisesRegex(ValueError, "identity or timeline"):
            self.verify(pose_plan=source, pose_plan_pin=digest(source))
