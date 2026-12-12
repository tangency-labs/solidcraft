#!/usr/bin/env python3
"""Independent complex-amplitude and return-energy check for native contact EXRs."""
import argparse
import cmath
import json
import math
from pathlib import Path

import numpy as np
import OpenEXR

INCIDENT = np.array([0.85, 0.88, 0.92])
SIGMA = np.array([0.025, 0.015, 0.005])
CONDUCTOR = [complex(n, k) for n, k in zip([0.20, 0.82, 1.35], [3.1, 2.4, 1.9])]
IDEAL_POWER = np.array([0.25, 0.5, 0.75])


def reflectance(cos_i, relative_index):
    """Average squared s/p amplitudes, using complex transmitted angle."""
    cos_t = cmath.sqrt(1 - (1 - cos_i * cos_i) / (relative_index * relative_index))
    s = (cos_i - relative_index * cos_t) / (cos_i + relative_index * cos_t)
    p = (relative_index * cos_i - cos_t) / (relative_index * cos_i + cos_t)
    return (abs(s) ** 2 + abs(p) ** 2) / 2


def rgb(path):
    frame = OpenEXR.File(str(path), separate_channels=True)
    colors = np.stack([frame.channels()[k].pixels for k in "RGB"], axis=-1).astype(np.float64)
    if not np.isfinite(colors).all() or colors.shape != (95, 129, 3):
        raise ValueError(f"{path}: nonfinite or malformed narrow-frame RGB")
    return colors


def conductor_expected(eta, cosine, twice_distance):
    specular = np.array([reflectance(cosine, m / eta) for m in CONDUCTOR])
    single_return = specular * np.exp(-SIGMA * twice_distance / cosine)
    front = ((eta - 1) / (eta + 1)) ** 2
    # Near normal, independent geometric sum over internal round trips.
    return INCIDENT * (front + (1 - front) ** 2 * single_return / (1 - front * single_return))


def verify(folder):
    results = {}
    for shape, twice_distance in (("enclosed", 12), ("bonded", 32)):
        ideal = INCIDENT * IDEAL_POWER * np.exp(-SIGMA * twice_distance)
        expected = {
            "normal-reference": (ideal, "center_max", 2e-6),
            "conductor-normal": (conductor_expected(1, 1, twice_distance), "center_max", 2e-6),
            "conductor-oblique": (
                conductor_expected(1, math.cos(0.30), twice_distance), "center_max", 8e-6
            ),
            "conductor-relative": (
                conductor_expected(1.48, 1, twice_distance), "full_frame_mean_max", 5e-4
            ),
        }
        for suffix, (goal, metric, limit) in expected.items():
            name = f"{shape}-{suffix}"
            actual = rgb(folder / f"{name}.exr")
            if metric == "center_max":
                observed = float(np.abs(actual[42:53, 59:70] - goal).max())
            else:
                observed = float(np.abs(actual.mean(axis=(0, 1)) - goal).max())
            if observed > limit:
                raise ValueError(f"{name}: {metric}={observed} > {limit}")
            results[name] = {"metric": metric, "absolute_rgb_error": observed, "threshold": limit}
    exterior = np.array([reflectance(1, m) for m in CONDUCTOR]) * INCIDENT
    err = float(np.abs(rgb(folder / "bonded-conductor-exterior.exr")[42:53, 59:70] - exterior).max())
    if err > 2e-6:
        raise ValueError(f"exterior conductor normal-incidence error: {err}")
    results["bonded-conductor-exterior"] = {"metric": "center_max", "absolute_rgb_error": err, "threshold": 2e-6}
    return results


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("fixture_directory", type=Path)
    print(json.dumps(verify(cli.parse_args().fixture_directory), indent=2))
