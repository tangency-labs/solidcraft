"""Temporal gate integration through actual on-disk linear EXR frames."""
import json
from pathlib import Path
import tempfile
import unittest

import numpy as np

from check_denoise_quality import digest
from check_denoise_temporal import gate, ROLES
from test_denoise_quality import exr


class TemporalTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.alpha = np.ones((32, 48), dtype=np.float32)
        self.alpha[:, :2] = 0

    def sequence(self, profile):
        rng = np.random.default_rng(108)
        frames = []
        prev = None
        for i in range(5):
            ref = np.full((32, 48, 3), .13, dtype=np.float32)
            x = 10 + (0 if profile == "static" else 3*i)
            ref[10:20, x:x+8] = [.4, .18, .9]
            noise = rng.normal(0, .03, ref.shape).astype(np.float32)
            raw = ref + noise
            filtered = ref + noise*.01
            if prev is not None and profile == "lagging":
                filtered = prev + noise*.01
            if profile == "flicker":
                filtered = filtered + (.12 if i % 2 else -.12)
            if profile == "alpha":
                output_alpha = self.alpha.copy()
                output_alpha[2, 4] = .9
            else:
                output_alpha = self.alpha
            row = {"index": i}
            for role, rgb, a in zip(ROLES, (raw, filtered, ref),
                                    (self.alpha, output_alpha, self.alpha)):
                rgb[self.alpha == 0] = 0
                p = self.root / f"{i}-{role}.exr"
                exr(p, rgb, a, role)
                row[role] = {"path": p.name, "sha256": digest(p)}
            frames.append(row)
            prev = ref
        manifest = self.root / "clip.json"
        manifest.write_text(json.dumps({"frames": frames}))
        return manifest

    def test_motion_preserved_while_flicker_falls(self):
        r = gate(self.sequence("preserved"))
        self.assertTrue(r["accepted"])
        self.assertEqual(len(r["transitions"]), 4)
        self.assertTrue(all(x["candidate_flicker_rmse"] < .001 for x in r["transitions"]))

    def test_motion_lag_fails_even_with_quiet_static_context(self):
        r = gate(self.sequence("lagging"))
        self.assertFalse(r["accepted"])
        self.assertTrue(r["transitions"][0]["static_pass"])
        self.assertTrue(all(not x["motion_pass"] for x in r["transitions"]))

    def test_flicker_and_no_motion_reject(self):
        r = gate(self.sequence("flicker"))
        self.assertFalse(r["transitions"][0]["static_pass"])
        self.assertFalse(gate(self.sequence("static"))["motion_observed"])

    def test_changed_alpha_and_content_are_refused(self):
        with self.assertRaisesRegex(ValueError, "alpha"):
            gate(self.sequence("alpha"))
        m = self.sequence("preserved")
        p = self.root / "4-raw.exr"
        p.write_bytes(p.read_bytes()+b"changed")
        with self.assertRaisesRegex(ValueError, "trusted"):
            gate(m)


if __name__ == "__main__":
    unittest.main()
