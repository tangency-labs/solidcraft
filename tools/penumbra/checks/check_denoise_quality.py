#!/usr/bin/env python3
"""Read-only, fail-closed qualification of one scene-linear denoise derivative."""
import argparse
import hashlib
import io
import json
import re
from pathlib import Path

import numpy as np
import OpenEXR

MAX_PIXELS = 16_777_216
COLOR_NUMERIC_SHAPES = {
    "chromaticities": (8,),
    "adoptedNeutral": (2,),
    "whiteLuminance": (),
    "pixelAspectRatio": (),
}
COLOR_STRING_KEYS = ("colorInteropID", "renderingTransform", "lookModTransform")
COLOR_METADATA_KEYS = (*COLOR_NUMERIC_SHAPES, *COLOR_STRING_KEYS, "acesImageContainerFlag")


def digest(path):
    if not path.is_file():
        raise ValueError(f"{path.name}: expected a regular file")
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def rect(header, key):
    a = np.asarray(header[key])
    if a.shape != (2, 2):
        raise ValueError(f"invalid {key}")
    return tuple(int(q) for q in a.flatten())


def compare_metadata(expected, actual):
    """Compare the declaration, not just values that both files happen to carry."""
    if expected.keys() != actual.keys():
        raise ValueError("color or pixel aspect metadata presence differs")
    for key in expected:
        first, second = expected[key], actual[key]
        if key in COLOR_STRING_KEYS:
            if any(not isinstance(value, str) or not value.strip() for value in (first, second)):
                raise ValueError(f"invalid {key} metadata")
            if key == "colorInteropID" and "data" in (first, second):
                raise ValueError("colorInteropID declares non-color data, not linear RGB")
            same = first == second
        elif key == "acesImageContainerFlag":
            if any(type(value) is not int or value not in (0, 1) for value in (first, second)):
                raise ValueError(f"invalid {key} metadata")
            same = first == second
        else:
            a, b = (np.asarray(value, dtype=np.float64) for value in (first, second))
            shape = COLOR_NUMERIC_SHAPES[key]
            if (a.shape != shape or b.shape != shape or not np.isfinite(a).all() or
                    not np.isfinite(b).all() or (key == "pixelAspectRatio" and min(a, b) <= 0) or
                    (key == "whiteLuminance" and min(a, b) < 0)):
                raise ValueError(f"invalid {key} metadata")
            same = np.allclose(a, b, rtol=0, atol=1e-6)
        if not same:
            raise ValueError(f"{key} mismatch")


def read(path, *, verified_exr=None):
    kwargs = {"separate_channels": True, "num_threads": 1}
    # A caller that has already verified the captured bytes must not
    # reopen the source path between header and pixel decoding.
    def decode(**options):
        source = str(path) if verified_exr is None else io.BytesIO(verified_exr)
        return OpenEXR.File(source, **options, **kwargs)

    probe = decode(header_only=True)
    if len(probe.parts) != 1:
        raise ValueError(f"{path.name}: expected one OpenEXR part")
    head = probe.header()
    if head.get("type") != OpenEXR.scanlineimage:
        raise ValueError(f"{path.name}: only flat scanline EXR is supported")
    if {c.name for c in head.get("channels", ())} != set("RGBA"):
        raise ValueError(f"{path.name}: exactly scene-linear R,G,B,A required")
    bbox = rect(head, "dataWindow")
    display = rect(head, "displayWindow")
    width, height = bbox[2] - bbox[0] + 1, bbox[3] - bbox[1] + 1
    if not (1 <= width and 1 <= height and width * height <= MAX_PIXELS):
        raise ValueError(f"{path.name}: image exceeds pixel bound")
    img = decode()
    if (len(img.parts) != 1 or rect(img.header(), "dataWindow") != bbox or
            rect(img.header(), "displayWindow") != display):
        raise ValueError(f"{path.name}: header changed during inspection")
    cs = img.channels()
    if set(cs) != set("RGBA"):
        raise ValueError(f"{path.name}: scene-linear R,G,B,A required")
    xy = []
    for key in "RGBA":
        c = cs[key]
        a = c.pixels
        if (c.xSampling != 1 or c.ySampling != 1 or a.shape != (height, width) or
                a.dtype not in (np.float16, np.float32) or not np.isfinite(a).all()):
            raise ValueError(f"{path.name}: invalid {key} channel")
        xy.append(a.astype(np.float32, copy=False))
    alpha = xy.pop()
    if (((alpha < 0) | (alpha > 1)).any()):
        raise ValueError(f"{path.name}: alpha outside [0,1]")
    metadata = {k: head[k] for k in COLOR_METADATA_KEYS if k in head}
    loaded = img.header()
    compare_metadata(metadata, {k: loaded[k] for k in COLOR_METADATA_KEYS if k in loaded})
    return np.stack(xy, axis=-1), alpha, bbox, display, metadata


def rms(a, b, mask):
    # Row chunks limit peak working storage on a UHD frame; accumulate in float64.
    total = 0.0
    count = int(mask.sum())
    if not count:
        raise ValueError("no covered pixels for RMSE")
    for start in range(0, len(a), 128):
        sl = slice(start, start + 128)
        rows = mask[sl]
        err = a[sl][rows].astype(np.float64) - b[sl][rows]
        total += float(np.sum(err * err, dtype=np.float64))
    return float((total / (3 * count)) ** 0.5)


def edges(reference, filtered, mask, floor, max_orthogonal_error):
    # Reference gradients determine the sample locations; the noisy master and
    # filtered candidate cannot select which edges are graded. RGB projection
    # measures signed directional contrast and retains isoluminant color edges.
    values = []
    orthogonal_outliers = 0
    orthogonal_limit2 = max_orthogonal_error * max_orthogonal_error
    for axis in (0, 1):
        a, b = (np.moveaxis(x, axis, 0) for x in (reference, filtered))
        eligible = np.moveaxis(mask, axis, 0)
        for start in range(1, len(a), 128):
            stop = min(start + 128, len(a))
            u = a[start:stop].astype(np.float64) - a[start - 1:stop - 1]
            sq = np.einsum("...i,...i->...", u, u)
            # Compare magnitudes so an extreme but finite edge floor
            # cannot overflow or turn a zero gradient into a sample.
            keep = eligible[start:stop] & eligible[start - 1:stop - 1] & (np.sqrt(sq) >= floor)
            v = b[start:stop][keep].astype(np.float64) - b[start - 1:stop - 1][keep]
            direction, strength2 = u[keep], sq[keep]
            projection = np.einsum("...i,...i->...", v, direction) / strength2
            values.append(projection)
            # Signed projection alone is blind to a large color discontinuity
            # perpendicular to the true edge. Bound that error relative to
            # the same reference gradient, without storing a second image
            # worth of ratios. The comparison uses squared linear RGB norms.
            residual = v - projection[:, None] * direction
            residual2 = np.einsum("...i,...i->...", residual, residual)
            orthogonal_outliers += int(np.count_nonzero(
                residual2 > strength2 * orthogonal_limit2
            ))
    if not any(len(v) for v in values):
        return 0, None, None, 0
    d = np.concatenate(values)
    q = np.percentile(d, (5, 95))
    return len(d), float(q[0]), float(q[1]), orthogonal_outliers


def evaluate(raw, derivative, reference, args):
    a, al, bbox, disp, ma = raw
    b, bl, b_box, b_disp, mb = derivative
    r, rl, r_box, r_disp, mr = reference
    if not (bbox == b_box == r_box and disp == b_disp == r_disp):
        raise ValueError("data/display windows must match exactly")
    compare_metadata(ma, mb)
    compare_metadata(ma, mr)
    alpha_diff = np.count_nonzero(al != bl)
    ref_alpha = float(np.mean(np.abs(al - rl), dtype=np.float64))
    # In a premultiplied master preserving zero coverage includes preserving
    # exactly zero RGB there. Report pre-existing leaks separately.
    raw_leak = np.count_nonzero((al == 0) & np.any(a != 0, axis=-1))
    new_leak = np.count_nonzero((bl == 0) & np.any(b != 0, axis=-1))
    mask = (al > 0) & (rl > 0)
    before = rms(a, r, mask)
    after = rms(b, r, mask)
    gain = (before - after) / before if before else None
    count, q05, q95, orthogonal_outliers = edges(
        r, b, (al >= .99) & (rl >= .99), args.edge_floor, args.max_orthogonal_edge_error
    )
    report = {
        "alpha_changed_pixels": int(alpha_diff), "reference_alpha_mae": ref_alpha,
        "raw_zero_alpha_leak_pixels": int(raw_leak), "derivative_zero_alpha_leak_pixels": int(new_leak),
        "covered_rgb_pixels": int(mask.sum()), "raw_rgb_rmse": before, "derivative_rgb_rmse": after,
        "relative_rmse_gain": gain, "reference_hard_edge_pairs": count,
        "signed_edge_retention_p05": q05, "signed_edge_retention_p95": q95,
        "orthogonal_edge_outlier_pairs": orthogonal_outliers,
        "orthogonal_edge_outlier_fraction": orthogonal_outliers / count if count else None,
    }
    checks = {
        "alpha_exact": not alpha_diff,
        "reference_coverage_compatible": ref_alpha <= args.max_reference_alpha_mae,
        "masters_and_derivative_zero_alpha_black": not raw_leak and not new_leak,
        "rmse_improved": gain is not None and gain >= args.min_rmse_gain,
        "edges_sufficient": count >= args.min_edge_pairs,
        "hard_edge_retained": q05 is not None and q05 >= args.min_edge_retention,
        "no_hard_edge_overshoot": q95 is not None and q95 <= args.max_edge_retention,
        "no_orthogonal_edge_artifact": count > 0 and orthogonal_outliers * 20 <= count,
    }
    return report, checks


def parser():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("raw", "derivative", "reference"):
        p.add_argument(name, type=Path)
    p.add_argument("--raw-sha256", help="trusted capture SHA-256, if available")
    p.add_argument("--reference-sha256", help="trusted independent reference SHA-256, if available")
    p.add_argument("--min-rmse-gain", type=float, default=.10)
    p.add_argument("--edge-floor", type=float, default=.02, help="linear reference RGB gradient magnitude")
    p.add_argument("--min-edge-pairs", type=int, default=32)
    p.add_argument("--min-edge-retention", type=float, default=.90)
    p.add_argument("--max-edge-retention", type=float, default=1.35)
    p.add_argument("--max-orthogonal-edge-error", type=float, default=.35,
                   help="maximum orthogonal RGB error relative to reference gradient "
                        "for at least 95%% of qualified edge pairs")
    p.add_argument("--max-reference-alpha-mae", type=float, default=.02)
    return p


def check(args):
    bounds = (args.min_rmse_gain, args.edge_floor, args.min_edge_retention,
              args.max_edge_retention, args.max_reference_alpha_mae, args.max_orthogonal_edge_error)
    if (not np.isfinite(bounds).all() or not 0 < args.min_rmse_gain <= 1 or args.edge_floor <= 0 or
            not 0 < args.min_edge_retention <= 1 <= args.max_edge_retention or
            not 0 <= args.max_reference_alpha_mae <= 1 or
            not 0 < args.max_orthogonal_edge_error <= 1 or args.min_edge_pairs < 1):
        raise ValueError("invalid quality thresholds")
    paths = (args.raw, args.derivative, args.reference)
    if any(a.samefile(b) for i, a in enumerate(paths) for b in paths[i + 1:]):
        raise ValueError("raw, derivative and independent reference must be distinct files")
    initial = [digest(p) for p in paths]
    if initial[2] in initial[:2]:
        raise ValueError("reference is byte-identical to another input; not independent evidence")
    for pin, actual, label in ((args.raw_sha256, initial[0], "raw"),
                               (args.reference_sha256, initial[2], "reference")):
        if pin is not None and (not re.fullmatch(r"[a-fA-F0-9]{64}", pin) or pin.lower() != actual):
            raise ValueError(f"{label} does not match the trusted capture SHA-256")
    report, checks = evaluate(*(read(x) for x in paths), args)
    after = [digest(p) for p in paths]
    checks["inputs_unchanged"] = initial == after
    return dict(accepted=all(checks.values()), checks=checks, metrics=report,
                input_sha256=dict(zip(("raw", "derivative", "reference"), initial)),
                after_sha256=dict(zip(("raw", "derivative", "reference"), after)),
                thresholds=dict(min_rmse_gain=args.min_rmse_gain, edge_floor=args.edge_floor,
                                min_edge_pairs=args.min_edge_pairs, min_edge_retention=args.min_edge_retention,
                                max_edge_retention=args.max_edge_retention,
                                max_orthogonal_edge_error=args.max_orthogonal_edge_error,
                                max_orthogonal_edge_outlier_fraction=.05,
                                max_reference_alpha_mae=args.max_reference_alpha_mae))


def main():
    args = parser().parse_args()
    try:
        report = check(args)
    except (OSError, ValueError, RuntimeError, KeyError) as error:
        print(json.dumps({"accepted": False, "input_error": str(error)}))
        return 2
    print(json.dumps(report, indent=2, allow_nan=False))
    return 0 if report["accepted"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
