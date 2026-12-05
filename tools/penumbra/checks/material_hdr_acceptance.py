#!/usr/bin/env python3
"""Independent linear-color, rotation and backdrop acceptance for penumbra_hdri."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import unittest

import numpy as np
from check_aging import components, pixels


def synthetic_hdr(width=128, height=64):
    """Equirectangular linear-sRGB HDRI, +Z poles, +X seam. No source assets."""
    if not 8 <= width <= 32767 or not 1 <= height <= 32767:
        raise ValueError("invalid RGBE dimensions")
    theta = math.pi * (np.arange(height) + 0.5) / height
    phi = math.tau * (np.arange(width) + 0.5) / width
    # Round around the exact midpoint so complementary angles remain complementary.
    x = np.rint(88 * np.sin(theta)[:, None] * np.cos(phi)).astype(int)
    y = np.rint(88 * np.sin(theta)[:, None] * np.sin(phi)).astype(int)
    red, green, blue = 128 + x, np.full(x.shape, 88), 128 + y
    exponent = np.full(x.shape, 128)
    out = bytearray(b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n"
                    b"PRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n\n")
    out.extend(f"-Y {height} +X {width}\n".encode("ascii"))
    for ys in range(height):
        out.extend((2, 2, width >> 8, width & 255))
        for table in (red, green, blue, exponent):
            for xs in range(0, width, 128):
                values = table[ys, xs:xs+128].astype(np.uint8).tobytes()
                out.append(len(values))
                out.extend(values)
    return bytes(out)


def group_mean(img, region):
    count = int(region.sum())
    if count < 10:
        raise ValueError("too few fully covered matte pixels in region")
    return img[region, :3].mean(axis=0, dtype=np.float64)


def glossy_response(original, rotated, uniform, region):
    # The adjacent white sphere and grazing rim can contain multiple-surface
    # paths. Use a fixed 3-pixel erosion of fully covered steel, determined
    # only from geometry/alpha, not from radiance or error thresholds.
    h, w = region.shape
    expanded = np.pad(region, 3)
    core = np.logical_and.reduce(
        [expanded[y:y+h, x:x+w] for y in range(7) for x in range(7)]
    )
    count = int(core.sum())
    if count < 30:
        raise ValueError("too few fully covered glossy interior pixels")
    before, after, unit = (a[core, :3].astype(np.float64) for a in (original, rotated, uniform))
    if np.min(unit) < .05 or np.max(unit) > .3501:
        raise ValueError("glossy uniform-sky control is dark or exceeds incident radiance")
    # Normalize each channel/pixel with the white-sky witness so that the
    # intentionally different RGB steel reflectances do not mimic a mapping
    # change. Under a quarter-turn, red exchanges with blue and the new blue
    # complements the old red. Green in the source is constant.
    before *= .35 / unit
    after *= .35 / unit
    errors = np.maximum.reduce([
        np.abs(after[:, 0] - before[:, 2]),
        np.abs(after[:, 2] + before[:, 0] - 1.),
        np.abs(before[:, 1] - 88/256),
        np.abs(after[:, 1] - 88/256),
    ])
    tail = float(np.quantile(errors, .95))
    if tail > .025:
        raise ValueError(f"glossy direction/rotation exchange changed (P95 {tail:.6f})")
    def contrast(x):
        return float(np.max(np.quantile(x[:, [0,2]], .95, axis=0)
                            - np.quantile(x[:, [0,2]], .05, axis=0)))
    reflected_contrast = min(contrast(before), contrast(after))
    if reflected_contrast < .15:
        raise ValueError("glossy directional reflection lost contrast")
    return {"pixels": count, "max_exchange_error_p95": tail,
            "reflected_directional_contrast": reflected_contrast,
            "scope": "polished steel reflection, not glossy HDRI MIS"}


def audit_arrays(original, rotated, double, solid, uniform):
    imgs = original, rotated, double, solid, uniform
    if not all(x.shape == original.shape and x.ndim == 3 and x.shape[2] == 4 for x in imgs):
        raise ValueError("expected identical RGBA image dimensions")
    if not all(np.isfinite(x).all() and (x >= 0).all() and (x[:, :, 3] <= 1).all() for x in imgs):
        raise ValueError("nonfinite, negative, or out-of-range RGBA")
    if not all(np.array_equal(a[:, :, 3].view(np.uint32), original[:, :, 3].view(np.uint32)) for a in imgs):
        raise ValueError("camera coverage changed under lighting or backdrop")
    if not np.array_equal(original.view(np.uint32), solid.view(np.uint32)):
        raise ValueError("solid backdrop leaked into the linear master")
    clear = original[:, :, 3] == 0
    if not clear.any() or any(np.any(a[clear, :3] != 0) for a in imgs):
        raise ValueError("master must keep clear pixels premultiplied and zero")
    peak_error = float(np.max(np.abs(double[:, :, :3] - 2*original[:, :, :3])))
    if peak_error > 1e-6:
        raise ValueError(f"exposure is not linear: {peak_error}")
    groups = sorted(components(original[:, :, 3] > 0), key=lambda g: np.mean(g[1]))
    if len(groups) != 2:
        raise ValueError("expected separate matte and metal coupons")
    matte = np.zeros(original.shape[:2], dtype=bool)
    matte[groups[0]] = True
    matte &= original[:, :, 3] == 1
    y, x = np.nonzero(matte)
    regions = {"matte": matte, "left": matte & (np.indices(matte.shape)[1] <= np.median(x)),
               "right": matte & (np.indices(matte.shape)[1] > np.median(x))}
    results = {}
    for key, region in regions.items():
        p, q, white = (group_mean(a, region) for a in (original, rotated, uniform))
        # Under +90° about Z, the original +X red lobe becomes +Y,
        # while the original +Y blue lobe becomes -X. Environment-only,
        # linear transport: G is constant and rotation-invariant.
        transfer = max(abs(q[0] - p[2]), abs(q[2] + p[0] - 1.0))
        green_error = max(abs(p[1] - 88/256), abs(q[1] - 88/256))
        uniform_error = float(np.max(np.abs(white - 0.35)))
        # Modest allowances: 72 spp, white sphere self/neighbor geometry.
        if transfer > .025 or green_error > .014 or uniform_error > .015:
            raise ValueError(f"{key}: rotation={transfer:.6f}, green={green_error:.6f}, furnace={uniform_error:.6f}")
        results[key] = {"pixels": int(region.sum()), "original_rgb": p.tolist(),
                        "rotated_rgb": q.tolist(), "max_rotation_exchange_error": transfer,
                        "constant_green_error": green_error, "uniform_rgb_error": uniform_error}
    # A flattening implementation could satisfy exchange for constant colors,
    # so demand a real direction-dependent response in the native images.
    def means(key, channel):
        return np.asarray(results[key][channel], dtype=float)
    a, b = means("left", "original_rgb"), means("right", "original_rgb")
    rot_a, rot_b = means("left", "rotated_rgb"), means("right", "rotated_rgb")
    if max(abs(a[0] - b[0]), abs(a[2] - b[2])) < .05 or max(abs(rot_a[0] - rot_b[0]), abs(rot_a[2] - rot_b[2])) < .05:
        raise ValueError("directional contrast disappeared")
    metal = np.zeros_like(clear)
    metal[groups[1]] = True
    metal &= original[:, :, 3] == 1
    return {"pixels": int(np.prod(clear.shape)), "clear_pixels": int(clear.sum()),
            "double_exposure_peak_error": peak_error,
            "solid_backdrop_raw_master_equal": True, "matte_response": results,
            "glossy_response": glossy_response(original, rotated, uniform, metal)}


def check(directory):
    names = "original", "rotated-90", "double-exposure", "solid-backdrop", "constant-sky"
    report = audit_arrays(*(pixels(directory / f"{n}.exr") for n in names))
    if (directory / "original.png").read_bytes() == (directory / "solid-backdrop.png").read_bytes():
        raise ValueError("backdrop control had no visible effect on PNG")
    return report


class ContractTest(unittest.TestCase):
    def arrays(self):
        im = np.zeros((24, 50, 4), dtype=np.float32)
        im[3:15, 2:14, 3] = 1
        im[3:15, 34:46, 3] = 1
        a, b, d, s, w = [im.copy() for _ in range(5)]
        for col, rgb in ((slice(2, 8), [0.2, 88/256, 0.4]), (slice(8, 14), [0.8, 88/256, 0.6])):
            a[3:15, col, :3] = rgb
            b[3:15, col, :3] = [rgb[2], rgb[1], 1-rgb[0]]
        # Unequal steel reflectance avoids blessing unnormalized RGB checks.
        metal_tint = np.asarray([.81, .84, .88])
        for col, rgb in ((slice(34, 40), [.17, 88/256, .33]), (slice(40, 46), [.71, 88/256, .81])):
            a[3:15, col, :3] = np.asarray(rgb) * metal_tint
            b[3:15, col, :3] = np.asarray([rgb[2], rgb[1], 1-rgb[0]]) * metal_tint
        d[:, :, :3] = 2*a[:, :, :3]
        s[:] = a
        w[3:15, 2:14, :3] = .35
        w[3:15, 34:46, :3] = .35 * metal_tint
        return [a, b, d, s, w]

    def test_reference_arrays_pass(self):
        self.assertTrue(audit_arrays(*self.arrays())["solid_backdrop_raw_master_equal"])

    def test_backdrop_and_rotation_defects_rejected(self):
        a = self.arrays()
        a[3][0, 0, 0] = 1
        with self.assertRaisesRegex(ValueError, "backdrop leaked"):
            audit_arrays(*a)
        a = self.arrays()
        a[1] = a[0].copy()
        with self.assertRaisesRegex(ValueError, "rotation"):
            audit_arrays(*a)

    def test_clear_rgb_rejected_even_when_backdrop_unchanged(self):
        a = self.arrays()
        a[0][0, 0, :3] = a[3][0, 0, :3] = 1
        with self.assertRaisesRegex(ValueError, "premultiplied"):
            audit_arrays(*a)

    def test_glossy_failures_do_not_hide_behind_working_matte(self):
        frames = self.arrays()
        frames[1][:,34:46] = frames[0][:,34:46]
        with self.assertRaisesRegex(ValueError, "glossy direction/rotation"):
            audit_arrays(*frames)
        frames = self.arrays()
        for frame in frames:
            frame[:,34:46,:3] = 0
        with self.assertRaisesRegex(ValueError, "glossy uniform-sky"):
            audit_arrays(*frames)

    def test_glossy_flattening_cannot_pass_rotation_invariance(self):
        a,b,d,s,w = self.arrays()
        steel = np.asarray([.81,.84,.88])
        flattened = np.asarray([.5, 88/256, .5]) * steel
        for frame in (a,b,s):
            frame[3:15,34:46,:3] = flattened
        d[3:15,34:46,:3] = 2 * flattened
        with self.assertRaisesRegex(ValueError, "glossy directional reflection lost contrast"):
            audit_arrays(a,b,d,s,w)

    def test_hdr_has_deterministic_color_primaries_and_nonzero_source(self):
        b = synthetic_hdr()
        self.assertEqual(b, synthetic_hdr())
        self.assertIn(b"PRIMARIES=0.64", b)
        self.assertIn(b"-Y 64 +X 128", b)
        self.assertGreater(len(b), 128*64*4)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--make-hdr", type=Path)
    group.add_argument("--native-report", type=Path)
    group.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(ContractTest))
        return 0 if result.wasSuccessful() else 1
    if args.make_hdr is not None:
        data = synthetic_hdr()
        with args.make_hdr.open("xb") as file:
            file.write(data)
        print(hashlib.sha256(data).hexdigest())
    else:
        print(json.dumps(check(args.native_report), indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
