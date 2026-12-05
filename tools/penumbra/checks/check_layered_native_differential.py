#!/usr/bin/env python3
"""Compare same-backend HEAD/candidate frames without weakening native gates."""

import argparse
import hashlib
import json
from pathlib import Path
import unittest

import numpy as np

from check_aging import pixels, validate_rgba
import check_layered_metallic as direct
import check_layered_sky as sky
import material_hdr_acceptance as hdri


HDR_NAMES = frozenset(("constant-sky", "double-exposure", "original", "rotated-90", "solid-backdrop"))
FIXTURES = {
    "direct": (direct.EXPECTED, direct.check),
    "sky": (sky.EXPECTED, sky.check),
    "hdri": (HDR_NAMES, hdri.check),
}


def compare_arrays(name, base, candidate):
    validate_rgba(f"{name} HEAD", base)
    validate_rgba(f"{name} candidate", candidate, base.shape)
    alpha = base[:, :, 3]
    if not np.any(alpha == 0) or not np.any(alpha > 0):
        raise ValueError(f"{name}: fixture must exercise covered and clear film")
    base_bits, candidate_bits = base.view(np.uint32), candidate.view(np.uint32)
    if not np.array_equal(base_bits[:, :, 3], candidate_bits[:, :, 3]):
        raise ValueError(f"{name}: primary alpha changed")
    changed = np.any(base_bits[:, :, :3] != candidate_bits[:, :, :3], axis=2)
    if changed.any():
        detail = np.abs(base[:, :, :3].astype(np.float64) - candidate[:, :, :3])
        raise ValueError(f"{name}: {changed.sum()} RGB pixels changed, max delta {detail.max():.9g}")
    return {"pixels": int(alpha.size), "covered_pixels": int(np.count_nonzero(alpha))}


def capture_inventory(directory):
    return {p.name for p in directory.iterdir() if p.suffix in (".exr", ".png") and p.is_file()}


def same_bytes(baseline, candidate):
    if baseline.samefile(candidate):
        raise ValueError(f"{baseline.name}: HEAD and candidate refer to the same file")
    head = hashlib.sha256(baseline.read_bytes()).hexdigest()
    new = hashlib.sha256(candidate.read_bytes()).hexdigest()
    if head != new:
        raise ValueError(f"{baseline.name}: file bytes changed despite equal linear pixels")
    return head


def compare_directory(profile, baseline, candidate):
    if baseline.samefile(candidate):
        raise ValueError("use independent HEAD and candidate captures")
    expected_names, check_fixture = FIXTURES[profile]
    expected_files = {f"{name}.{suffix}" for name in expected_names for suffix in ("exr", "png")}
    for label, directory in (("HEAD", baseline), ("candidate", candidate)):
        found = capture_inventory(directory)
        if found != expected_files:
            raise ValueError(f"{label} inventory: missing={sorted(expected_files-found)}, extra={sorted(found-expected_files)}")
        check_fixture(directory)
    report = {}
    for name in sorted(expected_names):
        a, b = [directory / f"{name}.exr" for directory in (baseline, candidate)]
        rec = compare_arrays(name, pixels(a), pixels(b))
        rec["exr_sha256"] = same_bytes(a, b)
        rec["png_sha256"] = same_bytes(a.with_suffix(".png"), b.with_suffix(".png"))
        report[name] = rec
    return {"profile": profile, "bit_exact_pairs": len(report), "results": report}


class Tests(unittest.TestCase):
    @staticmethod
    def fixture():
        baseline = np.zeros((2, 2, 4), dtype="<f4")
        baseline[0, 0] = [.5, .25, .75, .5]
        return baseline

    def test_exact_capture(self):
        image = self.fixture()
        self.assertEqual(compare_arrays("witness", image, image.copy())["covered_pixels"], 1)

    def test_alpha_and_leak_mutations(self):
        head = self.fixture()
        candidate = head.copy()
        candidate[0, 0, 3] = 1
        with self.assertRaisesRegex(ValueError, "primary alpha"):
            compare_arrays("witness", head, candidate)
        candidate = head.copy()
        candidate[1, 0, 0] = .01
        with self.assertRaisesRegex(ValueError, "outside covered"):
            compare_arrays("witness", candidate, candidate)

    def test_one_ulp_is_not_silently_removed(self):
        head = self.fixture()
        candidate = head.copy()
        candidate[0, 0, 0] = np.nextafter(candidate[0, 0, 0], np.float32(1))
        with self.assertRaisesRegex(ValueError, "1 RGB pixels"):
            compare_arrays("witness", head, candidate)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("fixture", nargs="?", choices=tuple(FIXTURES))
    parser.add_argument("head", nargs="?", type=Path)
    parser.add_argument("candidate", nargs="?", type=Path)
    args = parser.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(Tests)
        return int(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
    if not all((args.fixture, args.head, args.candidate)):
        parser.error("provide FIXTURE HEAD_DIR CANDIDATE_DIR")
    print(json.dumps(compare_directory(args.fixture, args.head, args.candidate), indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
