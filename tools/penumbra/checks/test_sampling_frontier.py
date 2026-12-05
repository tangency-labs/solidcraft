"""Small on-disk linear EXR checks for the timing/quality comparator."""
import json
from pathlib import Path
import tempfile
import unittest

import numpy as np

from compare_sampling_frontier import compare
from test_denoise_quality import exr


class Frontier(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        rgb = np.ones((4, 6, 3), np.float32)
        alpha = np.ones((4, 6), np.float32)
        alpha[:, 1] = .5
        exr(self.root / "ref.exr", rgb, alpha, "reference")
        exr(self.root / "uniform.exr", rgb*.99, alpha, "uniform")
        exr(self.root / "adaptive.exr", rgb*.9, alpha*.95, "adaptive")
        self.pair = dict(case="pose", seed=5, reference="ref.exr",
                         baseline="uniform.exr", candidate="adaptive.exr",
                         wall=[dict(baseline_s=.7, candidate_s=1.)])

    def measure(self, pairs):
        p = self.root / "manifest.json"
        p.write_text(json.dumps({"pairs": pairs}))
        return compare(p)

    def test_quality_and_time_have_to_win_together(self):
        good = self.measure([self.pair])
        self.assertEqual(good["baseline_dominates"], 1)
        self.assertFalse(good["promotes_default"])
        tradeoff = self.measure([self.pair | {"wall": [{"baseline_s": .7, "candidate_s": .5}]}])
        self.assertEqual(tradeoff["candidate_dominates"] + tradeoff["baseline_dominates"], 0)

    def test_invalid_sources_pairs_and_wall_time_refuse(self):
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.measure([self.pair, self.pair])
        with self.assertRaisesRegex(ValueError, "independent"):
            self.measure([self.pair | {"reference": "uniform.exr"}])
        for a,b in [(False, 1.), (1., 0.), (1e-300, 1e300)]:
            with self.subTest(a=a,b=b), self.assertRaisesRegex(ValueError, "wall"):
                self.measure([self.pair | {"wall": [{"baseline_s": a, "candidate_s": b}]}])
