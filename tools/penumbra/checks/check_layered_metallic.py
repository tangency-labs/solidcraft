#!/usr/bin/env python3
"""Check direct material affine behavior in native Penumbra linear masters."""
import argparse
import json
from pathlib import Path
import unittest

import numpy as np

from check_aging import pixels

FAMILIES = ("uncoated", "coated")
WEIGHTS = (0, 20, 50, 80, 100)
EXACT = {
    **{f"{family}-{n:03}-stock": f"{family}-{n:03}"
       for family in FAMILIES for n in (0, 100)},
    "uncoated-050-zero-coat": "uncoated-050",
    "coated-050-per-face": "coated-050",
}
EXPECTED = {f"{family}-{n:03}" for family in FAMILIES for n in WEIGHTS} | set(EXACT)


def audit(frames):
    if set(frames) != EXPECTED:
        raise ValueError(f"wrong material capture matrix: missing {sorted(EXPECTED - set(frames))}")
    first = frames["uncoated-000"]
    if first.ndim != 3 or first.shape[2] != 4:
        raise ValueError("the reference must be an RGBA image")
    alpha = first[:, :, 3]
    covered = alpha > 0
    clear = alpha == 0
    if not clear.any() or not (alpha == 1).any():
        raise ValueError("the fixture must expose both scene coverage and empty film")

    for name, image in frames.items():
        if (image.shape != first.shape or image.dtype != np.dtype("<f4")
                or not np.isfinite(image).all() or np.any(image < 0)
                or np.any(image[:, :, 3] > 1)):
            raise ValueError(f"{name}: invalid Float32 RGBA master")
        if not np.array_equal(image[:, :, 3].view(np.uint32), alpha.view(np.uint32)):
            raise ValueError(f"{name}: material changed alpha coverage")
        if np.any(image[clear, :3] != 0):
            raise ValueError(f"{name}: color escaped coverage")

    for actual, control in EXACT.items():
        if not np.array_equal(frames[actual].view(np.uint32), frames[control].view(np.uint32)):
            raise ValueError(f"{actual}: native master differs from {control}")

    checks = {}
    for family in FAMILIES:
        dielectric = frames[f"{family}-000"][covered, :3].astype(np.float64)
        metal = frames[f"{family}-100"][covered, :3].astype(np.float64)
        if np.max(np.abs(dielectric - metal)) < .01:
            raise ValueError(f"{family}: collapsed pure endpoints")
        for weight in (20, 50, 80):
            name = f"{family}-{weight:03}"
            m = weight / 100
            expected = (1-m)*dielectric + m*metal
            actual = frames[name][covered, :3]
            error = np.abs(actual - expected)
            limit = 1.5e-5 + 2e-6*np.maximum(dielectric, metal)
            if np.any(error > limit):
                raise ValueError(f"{name}: no longer a shared-coat affine mixture; max error {error.max():.8g}")
            checks[name] = float(error.max())

    coat = np.abs(frames["coated-050"][covered, :3] - frames["uncoated-050"][covered, :3])
    if np.max(coat) < .01 or np.count_nonzero(np.any(coat > 0.002, axis=1)) < .03*covered.sum():
        raise ValueError("active clearcoat had no independent visible signal")
    return {"pixels":int(alpha.size), "covered":int(covered.sum()), "exact_control_pairs":len(EXACT),
            "affine_rgb_max_error":checks, "coat_rgb_max_change":float(coat.max())}


def check(directory):
    found = {f.stem for f in directory.glob("*.exr") if f.is_file()}
    if found != EXPECTED:
        raise ValueError(f"wrong EXR inventory: missing={sorted(EXPECTED-found)}, extra={sorted(found-EXPECTED)}")
    frames = {name:pixels(directory / f"{name}.exr") for name in sorted(EXPECTED)}
    if frames["uncoated-000"].shape != (72,96,4):
        raise ValueError("unexpected native witness dimensions")
    result = audit(frames)
    for actual, control in EXACT.items():
        for ext in ("exr", "png"):
            if (directory / f"{actual}.{ext}").read_bytes() != (directory / f"{control}.{ext}").read_bytes():
                raise ValueError(f"{actual}: {ext} bytes differ from {control}")
    return result


class Tests(unittest.TestCase):
    @staticmethod
    def fixture():
        frames = {}
        for family in FAMILIES:
            extra = 0.03 if family == "coated" else 0.
            for n in WEIGHTS:
                f = np.zeros((3,4,4), dtype="<f4")
                f[1,1:3] = [.10+.09*n/100+extra,.12+.03*n/100+extra,.2-.01*n/100+extra,1.]
                f[2,1] = f[1,1] * 0.5
                frames[f"{family}-{n:03}"] = f
        frames.update({a:frames[b].copy() for a,b in EXACT.items()})
        return frames

    def test_valid(self):
        r = audit(self.fixture())
        self.assertEqual(r["exact_control_pairs"], 6)
        self.assertEqual(r["covered"], 3)
        self.assertEqual(len(r["affine_rgb_max_error"]), 6)

    def test_detects_metal_snap_and_double_coat(self):
        for name,value in (("uncoated-020",0.10),("coated-080",0.232)):
            frames=self.fixture()
            frames[name][1,1,0] = value
            with self.assertRaisesRegex(ValueError,"affine mixture"):
                audit(frames)

    def test_detects_body_face_disagreement_or_lost_coverage(self):
        frames=self.fixture()
        frames["coated-050-per-face"][1,1,0] += .0001
        with self.assertRaisesRegex(ValueError,"native master differs"):
            audit(frames)
        frames=self.fixture()
        frames["coated-020"][2,1,3] = .37
        with self.assertRaisesRegex(ValueError,"alpha coverage"):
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
    print(json.dumps(check(args.directory),indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
