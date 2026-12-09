#!/usr/bin/env python3
"""Compare native crossing control with an independent exact-rational ray oracle."""
import argparse
import json
from pathlib import Path

import numpy as np
import OpenEXR

from check_contact_reflectance import CONDUCTOR, reflectance
from check_interpenetrating_contact import controls, SIGMA


def read(path):
    f = OpenEXR.File(str(path), separate_channels=True)
    pixels = np.stack([f.channels()[c].pixels for c in "RGBA"], axis=-1).astype(np.float64)
    if pixels.shape != (95, 129, 4) or not np.isfinite(pixels).all():
        raise ValueError(f"{path}: invalid native narrow EXR")
    return pixels[42:53, 59:70]


def verify(folder):
    results = {}
    for (name, cosine), expectation in zip(
        (("front", 1.0), ("rear", 1.0), ("oblique", 1 / np.sqrt(1.25))),
        controls(),
    ):
        f0 = np.array([reflectance(cosine, m) for m in CONDUCTOR])
        conductor = f0 * np.exp(-np.asarray(SIGMA) * expectation.glass_mm)
        for suffix, target, limit in (
            ("", np.asarray(expectation.returned_rgb), 3e-5),
            ("-conductor", conductor, 3e-5),
            ("-black", np.zeros(3), 0.0),
        ):
            pixels = read(folder / f"{name}{suffix}.exr")
            if not np.all(pixels[..., 3] == 1.0):
                raise ValueError(f"{name}{suffix}: unexpected primary coverage")
            peak = float(np.abs(pixels[..., :3] - target).max())
            if peak > limit:
                raise ValueError(f"{name}{suffix}: reference error {peak} exceeds {limit}")
            results[name+suffix] = {"maximum_absolute_linear_rgb_error":peak,"threshold":limit,
                "reference_ior_matched_glass_mm":expectation.glass_mm}
    # At normal incidence the narrow centered camera hits the opaque
    # interior on each return. Include the front Fresnel term and the
    # analytic series of reflected internal round trips.
    eta = 1.48
    fresnel = ((eta - 1) / (eta + 1))**2
    rr = np.array([0.25, 0.5, 0.75]) * np.exp(-6 * np.asarray(SIGMA))
    target = fresnel + (1 - fresnel)**2 * rr / (1 - fresnel * rr)
    f = OpenEXR.File(str(folder / "front-refracting.exr"), separate_channels=True)
    pixels = np.stack([f.channels()[c].pixels for c in "RGBA"], axis=-1).astype(np.float64)
    if pixels.shape != (95, 129, 4) or not np.isfinite(pixels).all() or not np.all(pixels[..., 3] == 1.0):
        raise ValueError("front-refracting invalid film")
    error = float(np.abs(pixels[..., :3].mean(axis=(0, 1)) - target).max())
    if error > 0.0007:
        raise ValueError(f"front-refracting mean return error {error}")
    results["front-refracting"] = {"maximum_absolute_mean_linear_rgb_error":error,"threshold":0.0007,
        "glass_index":eta,"round_trip_mm_at_normal":6}
    return results

if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("fixture_directory", type=Path)
    print(json.dumps(verify(cli.parse_args().fixture_directory), indent=2))
