#!/usr/bin/env python3
"""Check native continuation through an authored layered surface to a uniform sky."""

import argparse
import json
from pathlib import Path
import unittest

import numpy as np

from check_aging import pixels


FAMILIES = ("uncoated", "coated")
WEIGHTS = (0, 50, 100)
DEPTH_ONE = "sky-depth-one"
EXPECTED = {f"sky-{family}-{n:03}" for family in FAMILIES for n in WEIGHTS} | {DEPTH_ONE}


def audit(frames):
    if set(frames) != EXPECTED:
        raise ValueError("wrong sky witness inventory")

    first = frames[DEPTH_ONE]
    if first.ndim != 3 or first.shape[2] != 4:
        raise ValueError("expected an RGBA image")
    alpha = first[:, :, 3]
    solid = alpha == 1
    empty = alpha == 0
    if not solid.any() or not empty.any():
        raise ValueError("expected both full hits and primary misses")
    if np.any(first[:, :, :3] != 0):
        raise ValueError("depth-one control unexpectedly transported sky radiance")

    means = {}
    for name, image in frames.items():
        if (image.shape != first.shape or image.dtype != np.dtype("<f4")
                or not np.isfinite(image).all() or np.any(image < 0)
                or np.any(image[:, :, 3] > 1)):
            raise ValueError(f"{name}: invalid Float32 RGBA master")
        if not np.array_equal(alpha.view(np.uint32), image[:, :, 3].view(np.uint32)):
            raise ValueError(f"{name}: continuation changed primary alpha")
        if np.any(image[empty, :3] != 0):
            raise ValueError(f"{name}: continuation leaked into primary misses")
        if name != DEPTH_ONE:
            means[name] = np.mean(image[solid, :3], axis=0, dtype=np.float64)
            if np.any(means[name] < .01) or np.any(means[name] > 1.01):
                raise ValueError(f"{name}: no bounded furnace response")

    residual = {}
    for family in FAMILIES:
        d, mid, m = (means[f"sky-{family}-{weight:03}"] for weight in WEIGHTS)
        if np.max(np.abs(d-m)) < .015:
            raise ValueError(f"{family}: collapsed pure endpoints")
        error = np.abs(mid - .5*(d+m))
        # Frame-average tolerance on a fixed-seed native Monte Carlo witness,
        # not a per-pixel match or a universal statistical error bound.
        if np.any(error > .003):
            raise ValueError(f"{family}: non-affine continuation {error.tolist()}")
        residual[family] = error.tolist()
    coat = np.abs(means["sky-coated-050"] - means["sky-uncoated-050"])
    if np.max(coat) < .015:
        raise ValueError("coat had no independent indirect signal")
    return {"foreground_pixels": int(solid.sum()), "mean_rgb": {k:v.tolist() for k,v in means.items()},
            "midpoint_rgb_abs_error": residual, "coat_rgb_abs_change": coat.tolist()}


def check(directory):
    frames = {p.stem: pixels(p) for p in directory.glob("*.exr") if p.is_file()}
    if DEPTH_ONE in frames and frames[DEPTH_ONE].shape != (72, 96, 4):
        raise ValueError("unexpected sky witness dimensions")
    return audit(frames)


class Tests(unittest.TestCase):
    @staticmethod
    def fixture():
        frames = {name:np.zeros((2, 2, 4), dtype="<f4") for name in EXPECTED}
        for name, image in frames.items():
            image[0, 0, 3] = 1
            if name != DEPTH_ONE:
                weight = int(name[-3:]) / 100
                image[0, 0, :3] = .2 + .05*weight + (.04 if name.startswith("sky-coated") else 0)
        return frames

    def test_passes_expected_witness(self):
        self.assertEqual(audit(self.fixture())["foreground_pixels"], 1)

    def test_rejects_bypassed_continuation(self):
        frames = self.fixture()
        frames[DEPTH_ONE][0, 0, 0] = .1
        with self.assertRaisesRegex(ValueError, "depth-one"):
            audit(frames)

    def test_rejects_non_affine_continuation(self):
        frames = self.fixture()
        frames["sky-coated-050"][0, 0, 0] = .5
        with self.assertRaisesRegex(ValueError, "non-affine"):
            audit(frames)

    def test_rejects_lost_coverage(self):
        frames = self.fixture()
        frames["sky-coated-050"][0, 0, 3] = .5
        with self.assertRaisesRegex(ValueError, "primary alpha"):
            audit(frames)

    def test_rejects_ignored_coat(self):
        frames = self.fixture()
        for weight in WEIGHTS:
            frames[f"sky-coated-{weight:03}"] = frames[f"sky-uncoated-{weight:03}"].copy()
        with self.assertRaisesRegex(ValueError, "coat had no independent"):
            audit(frames)

    def test_rejects_primary_miss_leak(self):
        frames = self.fixture()
        frames["sky-coated-050"][1, 0, 0] = .01
        with self.assertRaisesRegex(ValueError, "leaked"):
            audit(frames)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("directory", nargs="?", type=Path)
    mode.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(Tests)
        return int(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
    print(json.dumps(check(args.directory), indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
