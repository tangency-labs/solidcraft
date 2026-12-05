#!/usr/bin/env python3
"""Check metallic-map classes and ordered weathering on the stock opaque fixture."""

import argparse
import json
from pathlib import Path
import unittest

import numpy as np

from check_aging import pixels, validate_rgba

NAMES = ("zero", "one", "split", "forward", "reverse", "repeat")
EXACT_TOL = 1e-5
SIGNAL = .003


def audit(images):
    if set(images) != set(NAMES):
        raise ValueError("unexpected metallic-map witness inventory")
    split = images["split"]
    validate_rgba("split", split)
    alpha = split[:, :, 3]
    if not (alpha == 0).any() or not (alpha == 1).any():
        raise ValueError("fixture requires both clear and fully covered pixels")
    for name in NAMES:
        image = images[name]
        validate_rgba(name, image, split.shape)
        if not np.array_equal(image[:, :, 3].view(np.uint32), alpha.view(np.uint32)):
            raise ValueError(f"{name}: coverage changed")

    def absolute(a, b):
        return np.max(np.abs(images[a][:, :, :3] - images[b][:, :, :3]), axis=2)

    # Infer plateau masks with independently rendered all-0/all-1 maps;
    # neither screen axis nor a subjective rectangle selects the regions.
    unique = (alpha == 1) & (absolute("zero", "one") > SIGNAL)
    dielectric = unique & (absolute("split", "zero") <= EXACT_TOL)
    metal = unique & (absolute("split", "one") <= EXACT_TOL)
    if min(np.count_nonzero(dielectric), np.count_nonzero(metal)) < 32:
        raise ValueError("split projection must expose both metallic endpoints")

    # A Metal-targeted weathering layer must not alter projected dielectric;
    # a body-only classification would weather this plateau too.
    changes = {name: absolute("split", name) for name in ("forward", "reverse")}
    for name, change in changes.items():
        if np.any(change[dielectric] > EXACT_TOL):
            raise ValueError(f"{name}: weathering escaped the projected metal class")
        if np.count_nonzero(change[metal] > SIGNAL) < 16:
            raise ValueError(f"{name}: weathering did not affect projected metal")
    order_pixels = int(np.count_nonzero(metal & (absolute("forward", "reverse") > SIGNAL)))
    if order_pixels < 16:
        raise ValueError("layer order made no visible difference on projected metal")
    if not np.array_equal(images["forward"].view(np.uint32), images["repeat"].view(np.uint32)):
        raise ValueError("repeat was not deterministic")

    return {
        "dielectric_plateau_pixels": int(dielectric.sum()),
        "metal_plateau_pixels": int(metal.sum()),
        "order_different_metal_pixels": order_pixels,
        "max_dielectric_change": max(float(x[dielectric].max()) for x in changes.values()),
    }


def check(directory):
    expected = {f"{name}.{ext}" for name in NAMES for ext in ("png", "exr")}
    found = {p.name for p in directory.iterdir() if p.suffix in (".exr", ".png") and p.is_file()}
    if expected != found:
        raise ValueError(f"capture files mismatch (missing={expected-found}, extra={found-expected})")
    images = {name: pixels(directory / f"{name}.exr") for name in NAMES}
    if images["split"].shape != (64, 96, 4):
        raise ValueError("unexpected projected aging witness dimensions")
    result = audit(images)
    for ext in ("png", "exr"):
        if (directory / f"forward.{ext}").read_bytes() != (directory / f"repeat.{ext}").read_bytes():
            raise ValueError(f"repeat encoded {ext} was not deterministic")
    return result


class Tests(unittest.TestCase):
    @staticmethod
    def fixture():
        frames = {name: np.zeros((12, 12, 4), dtype="<f4") for name in NAMES}
        for image in frames.values():
            image[1:-1, 1:-1, 3] = 1
        for name, image in frames.items():
            image[1:-1, 1:6, :3] = .15 if name != "one" else .45
            image[1:-1, 6:-1, :3] = {"zero":.15, "forward":.25, "repeat":.25, "reverse":.35}.get(name,.45)
        return frames

    def test_valid(self):
        self.assertEqual(audit(self.fixture())["order_different_metal_pixels"], 50)

    def test_body_only_classifier_is_rejected(self):
        frames = self.fixture()
        frames["forward"][4, 3, 0] += .04
        with self.assertRaisesRegex(ValueError, "escaped the projected metal"):
            audit(frames)

    def test_sorted_or_ignored_layer_order_is_rejected(self):
        frames = self.fixture()
        frames["reverse"] = frames["forward"].copy()
        with self.assertRaisesRegex(ValueError, "layer order"):
            audit(frames)

    def test_absent_projection_is_rejected(self):
        frames = self.fixture()
        frames["split"] = frames["one"].copy()
        with self.assertRaisesRegex(ValueError, "both metallic endpoints"):
            audit(frames)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", type=Path)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(Tests)
        return int(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
    if not args.directory:
        parser.error("provide a native capture directory")
    print(json.dumps(check(args.directory), indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
