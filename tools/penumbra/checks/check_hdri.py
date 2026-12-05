#!/usr/bin/env python3
"""Independent linear comparison for the native matte/chrome HDRI A/B."""
import argparse
import json
from pathlib import Path
import unittest

import numpy as np
from PIL import Image
from check_aging import components, pixels

# Public penumbra_hdri fixture: no grading/backdrop texture, fixed sRGB swatch.
BACKGROUND = np.array([18, 23, 31], dtype=np.uint8)


def decode_srgb(value):
    return np.where(value <= .04045, value / 12.92, ((value + .055) / 1.055) ** 2.4)


def encode_srgb(value):
    return np.where(value <= .0031308, 12.92 * value, 1.055 * value ** (1 / 2.4) - .055)


def audit_presentation(alpha, original, solid):
    """Use decoded pixels, not differences in PNG compression or metadata."""
    shape = alpha.shape + (4,)
    if (original.shape != shape or solid.shape != shape
            or original.dtype != np.uint8 or solid.dtype != np.uint8):
        raise ValueError("presentation dimensions or pixel type differs from master")
    if not np.isfinite(alpha).all() or np.any((alpha < 0) | (alpha > 1)):
        raise ValueError("invalid linear coverage")
    clear, opaque = alpha == 0, alpha == 1
    partial = ~clear & ~opaque
    if not clear.any() or not opaque.any() or not partial.any():
        raise ValueError("presentation fixture needs clear, opaque and fractional coverage")
    expected = np.floor(alpha.astype(np.float64) * 255 + .5).astype(np.uint8)
    if not np.array_equal(original[:, :, 3], expected) or not np.all(solid[:, :, 3] == 255):
        raise ValueError("presentation alpha does not match the master and solid policy")
    if np.any(original[clear, :3] != 0) or np.any(solid[clear, :3] != BACKGROUND):
        raise ValueError("clear pixels do not show transparent black or the selected swatch")
    if not np.array_equal(original[opaque, :3], solid[opaque, :3]):
        raise ValueError("solid backdrop changed opaque foreground")

    # The transparent PNG reveals the unassociated foreground in display
    # sRGB. Undo its rounding through both valid bounds instead of assuming
    # the byte is an exact display-linear value, then blend with raw alpha.
    rgb = original[partial, :3].astype(np.float64)
    a = alpha[partial, None]
    bg = decode_srgb(BACKGROUND.astype(np.float64) / 255)
    rlo, rhi = (decode_srgb(np.clip((rgb+t)/255, 0, 1)) for t in (-.5,.5))
    lo, hi = (np.floor(255*encode_srgb(c*a + bg*(1-a))+.5) for c in (rlo,rhi))
    pixel = solid[partial, :3].astype(np.float64)
    if np.any((pixel < lo-1) | (pixel > hi+1)):
        raise ValueError("fractional coverage does not match display-linear composition")
    return {"clear":int(clear.sum()), "opaque_unchanged":int(opaque.sum()),
            "fractional_checked":int(partial.sum())}


def read_png(path):
    with Image.open(path) as im:
        if im.format != "PNG":
            raise ValueError("expected native PNG presentation")
        return np.asarray(im.convert("RGBA"))


def report(d):
    original, rotated, double, solid, uniform = [
        pixels(d / f"{name}.exr") for name in
        ("original", "rotated-90", "double-exposure", "solid-backdrop", "constant-sky")
    ]
    masters = original, rotated, double, solid, uniform
    if any(im.shape != original.shape for im in masters):
        raise ValueError("master dimensions changed")
    if any(not np.isfinite(im).all() or (im < 0).any() or (im[:, :, 3] > 1).any()
           for im in masters):
        raise ValueError("invalid scene-linear RGBA master")
    if not np.array_equal(original.view(np.uint32),solid.view(np.uint32)):
        raise ValueError("solid backdrop leaked into master")
    alpha = original[:, :, 3]
    for other in masters:
        if not np.array_equal(alpha.view(np.uint32), other[:, :, 3].view(np.uint32)):
            raise ValueError("HDRI setting changed coverage")
        if np.any(other[alpha == 0, :3] != 0):
            raise ValueError("master carries RGB outside coverage")
    error = float(np.max(np.abs(double[:,:,:3] - 2*original[:,:,:3])))
    if error > 1e-6:
        raise ValueError("doubling HDRI intensity did not double master RGB")
    groups = sorted(components(alpha > 0),key=lambda g: np.mean(g[1]))
    if len(groups) != 2:
        raise ValueError("expected one matte and one metal coupon")
    matte, metal = groups

    def interior(group):
        sample = tuple(np.asarray(group)[:,alpha[group] == 1])
        if not len(sample[0]):
            raise ValueError("fixture has no fully covered coupon pixels")
        return sample

    y = np.array([0.2126,0.7152,0.0722])

    def rotation(group):
        a,b = (x[interior(group)][:,:3] @ y for x in (original,rotated))
        changed = np.abs(a-b) > 0.02
        if np.count_nonzero(changed) <= len(a)*0.20 or float(np.mean(np.abs(a-b))) <= 0.1:
            raise ValueError("rotating HDRI failed to change matte illumination or metal reflection")
        return {"fully_covered_pixels":len(a),"changed_over_0_02":int(changed.sum()),
                "mean_original_Y":float(a.mean()),"mean_rotated_Y":float(b.mean())}

    average = float(((uniform[interior(matte)][:,:3]) @ y).mean())
    if abs(average-0.35) >= 0.015:
        raise ValueError("uniform Lambert oracle suggests lost energy or double count")
    composition = audit_presentation(alpha, read_png(d/"original.png"),
                                     read_png(d/"solid-backdrop.png"))
    return {"double_intensity_max_error":error,"uniform_matte_Y":average,"uniform_matte_expected_Y":0.35,
            "original_and_solid_backdrop_raw_master_equal":True,"presentation_pixels":composition,
            "environment_changes_matte":rotation(matte),"environment_changes_metal_reflections":rotation(metal)}


class PresentationTests(unittest.TestCase):
    @staticmethod
    def images():
        alpha = np.array([[0,.5,1.]], dtype=np.float32)
        clear = np.array([[[0,0,0,0],[200,100,50,128],[20,191,56,255]]], dtype=np.uint8)
        solid = np.array([[[18,23,31,255],[147,74,42,255],[20,191,56,255]]], dtype=np.uint8)
        return alpha, clear, solid

    def test_decoded_compose(self):
        self.assertEqual(audit_presentation(*self.images()),
                         {"clear":1,"opaque_unchanged":1,"fractional_checked":1})

    def test_invalid_coverage_cannot_hide_a_bad_edge(self):
        for bad in (float("nan"), -.1, 1.1):
            alpha, original, solid = self.images()
            alpha[0,1] = bad
            with self.assertRaisesRegex(ValueError, "invalid linear coverage"):
                audit_presentation(alpha, original, solid)

    def test_metadata_only_difference_cannot_pass(self):
        alpha, original, _ = self.images()
        with self.assertRaisesRegex(ValueError, "alpha"):
            audit_presentation(alpha, original, original.copy())

    def test_wrong_swatch_or_foreground_color_rejected(self):
        for i,message in ((0,"swatch"),(2,"foreground")):
            with self.subTest(i=i):
                alpha, original, solid = self.images()
                solid[0,i,0] += 1
                with self.assertRaisesRegex(ValueError, message):
                    audit_presentation(alpha, original, solid)

    def test_srgb_interpolation_at_edges_is_rejected(self):
        alpha, original, solid = self.images()
        solid[0,1,:3] = ((original[0,1,:3].astype(float) + BACKGROUND)/2).round()
        with self.assertRaisesRegex(ValueError, "display-linear"):
            audit_presentation(alpha, original, solid)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    group = p.add_mutually_exclusive_group(required=True)
    group.add_argument("directory", nargs="?", type=Path)
    group.add_argument("--self-test", action="store_true")
    args = p.parse_args()
    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(PresentationTests)
        raise SystemExit(not unittest.TextTestRunner(verbosity=2).run(suite).wasSuccessful())
    print(json.dumps(report(args.directory),indent=2))
