#!/usr/bin/env python3
"""Audit EXR denoise preservation without claiming reference image quality."""
import argparse
import json
from pathlib import Path
import re

import numpy as np

from check_denoise_quality import compare_metadata, digest, read

COVERAGE_THRESHOLD = .999999
EDGE_THRESHOLD = .5201
EDGE_EXPOSURE_SCALE = 12.


def neighbor_pairs():
    """Each orthogonal pair once, with no wraparound at image borders."""
    left = (slice(None), slice(None, -1))
    right = (slice(None), slice(1, None))
    top = (slice(None, -1), slice(None))
    bottom = (slice(1, None), slice(None))
    return (left, right), (top, bottom)


def protected_masks(rgb, alpha):
    boundary = alpha < COVERAGE_THRESHOLD
    coverage = boundary.copy()
    # Protect both endpoints if a pair touches fractional or zero coverage.
    for a, b in neighbor_pairs():
        coverage[a] |= boundary[b]
        coverage[b] |= boundary[a]
    # Accumulate in double so even finite f32 HDR peaks cannot overflow
    # when combined and scaled for the log-domain contrast calculation.
    luma = np.multiply(rgb[..., 0], .2126, dtype=np.float64)
    luma += np.multiply(rgb[..., 1], .7152, dtype=np.float64)
    luma += np.multiply(rgb[..., 2], .0722, dtype=np.float64)
    np.maximum(luma, 0., out=luma)
    luma *= EDGE_EXPOSURE_SCALE
    np.log1p(luma, out=luma)
    high, low = luma.copy(), luma.copy()
    for a, b in neighbor_pairs():
        for dst, src in ((a, b), (b, a)):
            np.maximum(high[dst], luma[src], out=high[dst])
            np.minimum(low[dst], luma[src], out=low[dst])
    return coverage, high - low >= EDGE_THRESHOLD


def audit(raw, derivative, raw_sha256=None, derivative_sha256=None):
    if raw.samefile(derivative):
        raise ValueError("raw and derivative must be distinct files")
    initial = {"raw": digest(raw), "derivative": digest(derivative)}
    for key, pin in (("raw", raw_sha256), ("derivative", derivative_sha256)):
        if pin is not None and (not re.fullmatch(r"[a-fA-F0-9]{64}", pin)
                                or initial[key] != pin.lower()):
            raise ValueError(f"{key} does not match the trusted SHA-256")
    src, alpha, win, display, meta = read(raw)
    dst, out_alpha, out_win, out_display, out_meta = read(derivative)
    if (win, display) != (out_win, out_display):
        raise ValueError("data/display windows must match exactly")
    compare_metadata(meta, out_meta)
    coverage, edges = protected_masks(src, alpha)
    # The preservation contract is bit-for-bit, including signed zero.
    changed = np.any(src.view(np.uint32) != dst.view(np.uint32), axis=-1)
    metrics = {
        "alpha_changed_pixels": int(np.count_nonzero(alpha.view(np.uint32) != out_alpha.view(np.uint32))),
        "raw_zero_alpha_leak_pixels": int(np.count_nonzero((alpha == 0) & np.any(src != 0, axis=-1))),
        "derivative_zero_alpha_leak_pixels": int(np.count_nonzero((out_alpha == 0) & np.any(dst != 0, axis=-1))),
        "protected_coverage_pixels": int(coverage.sum()),
        "protected_high_contrast_pixels": int(edges.sum()),
        "changed_protected_coverage_pixels": int(np.count_nonzero(coverage & changed)),
        "changed_protected_high_contrast_pixels": int(np.count_nonzero(edges & changed)),
        "changed_rgb_pixels": int(changed.sum()),
        "changed_opaque_rgb_pixels": int(np.count_nonzero(changed & (alpha == 1))),
    }
    checks = {
        "alpha_exact": metrics["alpha_changed_pixels"] == 0,
        "zero_alpha_black": metrics["raw_zero_alpha_leak_pixels"] ==
        metrics["derivative_zero_alpha_leak_pixels"] == 0,
        "protected_coverage_exact": metrics["changed_protected_coverage_pixels"] == 0,
        "protected_high_contrast_exact": metrics["changed_protected_high_contrast_pixels"] == 0,
        "opaque_pixels_filtered": metrics["changed_opaque_rgb_pixels"] > 0,
        "inputs_unchanged": initial == {"raw": digest(raw), "derivative": digest(derivative)},
    }
    return {
        "preservation_passed": all(checks.values()),
        "qualification": "preservation only; not independent reference accuracy",
        "size": [int(alpha.shape[1]), int(alpha.shape[0])],
        "input_sha256": initial, "checks": checks, "metrics": metrics,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("raw", type=Path)
    parser.add_argument("derivative", type=Path)
    parser.add_argument("--raw-sha256")
    parser.add_argument("--derivative-sha256")
    args = parser.parse_args()
    try:
        report = audit(**vars(args))
    except (OSError, ValueError, RuntimeError, KeyError) as error:
        report = {"preservation_passed": False, "error": str(error)}
    print(json.dumps(report, indent=2, allow_nan=False))
    return 0 if report["preservation_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
