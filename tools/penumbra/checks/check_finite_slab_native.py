#!/usr/bin/env python3
"""Compare the native planar single-pass witness with independent analytic transport."""
import argparse
import json
import math
from pathlib import Path

import numpy as np
import OpenEXR

from check_opus_finite_transmission import point_irradiance, rectangle_angular


def read(path):
    frame = OpenEXR.File(str(path), separate_channels=True)
    pixels = np.stack([frame.channels()[k].pixels for k in "RGBA"], axis=-1).astype(np.float64)
    if pixels.shape != (112, 160, 4) or not np.isfinite(pixels).all():
        raise ValueError(f"{path}: nonfinite or malformed narrow output")
    return pixels


def check(directory):
    shape = np.array([1.0, 0.8, 0.6])
    point = point_irradiance(18, 70, 12, 1.5, 0.025)
    spot = point_irradiance(18, 70, 12, 1.5, 0.025, math.cos(0.12), math.cos(0.43))
    rectangle = rectangle_angular(32, 20, 70, 12, 1.5, 0.025)
    matched = point_irradiance(18, 70, 12, 1.0, 0.025)
    refs = {
        "point": (point * 450 * shape / math.pi, 0.00015),
        "spot": (spot * 450 * shape / math.pi, 0.0005),
        "off-cone": (np.zeros(3), 0.0),
        "rectangle": (rectangle * 3 * shape / math.pi, 0.001),
        "mixed": (((point + spot) * 450 + 3 * rectangle) * shape / math.pi, 0.001),
        "matched-index-point": (matched * 450 * shape / math.pi, 0.00015),
    }
    summary = {}
    for name, (value, threshold) in refs.items():
        frame = read(directory / f"{name}.exr")
        if not np.all(frame[..., 3] == 1.0):
            raise ValueError(f"{name}: receiver coverage changed")
        if name == "off-cone" and np.any(frame[..., :3] != 0.0):
            raise ValueError("lamp outside its cone leaked light")
        measured = frame[..., :3].mean(axis=(0, 1))
        err = float(np.abs(measured - value).max())
        if err > threshold:
            raise ValueError(f"{name}: maximum mean linear RGB error {err} exceeds {threshold}")
        summary[name] = {
            "measured_mean_linear_rgb": measured.tolist(), "reference": value.tolist(),
            "max_absolute_mean_rgb_error": err, "threshold": threshold,
        }
    return summary


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("fixture_directory", type=Path)
    print(json.dumps(check(cli.parse_args().fixture_directory), indent=2))
