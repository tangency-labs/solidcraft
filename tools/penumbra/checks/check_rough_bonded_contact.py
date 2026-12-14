#!/usr/bin/env python3
"""Independent hemisphere quadrature of the synthetic one-bounce conductor.

No GPU random sequence, shader Fresnel algebra, or VNDF sampling is reused.
Dependencies: NumPy and OpenEXR. Input is the native ImageHost example output.
"""
import argparse
import json
from pathlib import Path

import numpy as np
import OpenEXR

ETA = np.array([0.20, 0.82, 1.35], dtype=np.float64)
K = np.array([3.1, 2.4, 1.9], dtype=np.float64)
ALPHA = 0.36


def integrate(theta, points, azimuths, eta, k, alpha):
    mu, weights = np.polynomial.legendre.leggauss(points)
    nl = (mu[:, None] + 1) / 2
    phi = (np.arange(azimuths) + 0.5) * (2 * np.pi / azimuths)
    nl = np.broadcast_to(nl, (points, azimuths))
    r = np.sqrt(1 - nl**2)
    light = np.stack((r * np.cos(phi), r * np.sin(phi), nl), axis=-1)
    view = np.array([np.sin(theta), 0.0, np.cos(theta)])
    half = light + view
    half /= np.linalg.norm(half, axis=-1, keepdims=True)
    nh = half[..., 2]
    vh = (half @ view)[..., None]
    index = np.array(eta) + 1j * np.array(k)
    transmitted_cosine = np.sqrt(1 - (1 - vh**2) / index**2)
    rs = (vh - index * transmitted_cosine) / (vh + index * transmitted_cosine)
    rp = (index * vh - transmitted_cosine) / (index * vh + transmitted_cosine)
    fresnel = (np.abs(rs)**2 + np.abs(rp)**2) / 2
    distribution = alpha**2 / (np.pi * (1 + nh**2 * (alpha**2 - 1))**2)

    def g1(mu):
        return 2 / (1 + np.sqrt(1 + alpha**2 * (1 / mu**2 - 1)))

    brdf_times_cosine = fresnel * (distribution * g1(view[2]) * g1(nl) / (4 * view[2]))[..., None]
    return np.einsum("i,ijc->c", weights / 2, brdf_times_cosine) * (2 * np.pi / azimuths)


def read(path):
    frame = OpenEXR.File(str(path), separate_channels=True)
    data = np.stack([frame.channels()[k].pixels for k in "RGBA"], axis=-1)
    assert np.isfinite(data).all()
    return data


def verify(folder):
    env = read(folder / "environment-control.exr")[..., :3].mean(axis=(0, 1), dtype=np.float64)
    results = {}
    for stem, angle, eta, k, alpha in (
        ("matched-normal", 0.0, ETA, K, ALPHA),
        ("matched-oblique", 0.42, ETA, K, ALPHA),
        ("explicit-higher-alpha", 0.42, ETA, K, 0.72),
        ("explicit-different-index", 0.42, [1.4, 0.36, 0.68], [0.65, 1.6, 2.2], ALPHA),
    ):
        fine = integrate(angle, 96, 512, eta, k, alpha)
        medium = integrate(angle, 64, 256, eta, k, alpha)
        assert np.max(np.abs(fine - medium)) < 1e-10
        assert np.all((0 < fine) & (fine < 1))
        actual = read(folder / f"{stem}.exr")[..., :3].mean(axis=(0, 1), dtype=np.float64)
        error = float(np.max(np.abs(actual - fine * env)))
        assert error < 0.003, (stem, actual, fine * env, error)
        results[stem] = {"observed": actual.tolist(), "expected": (fine * env).tolist(), "max_absolute_error": error}
    base = np.array(results["matched-oblique"]["observed"])
    changed_alpha = np.array(results["explicit-higher-alpha"]["observed"])
    changed_index = np.array(results["explicit-different-index"]["observed"])
    assert np.all(changed_alpha < base - 0.10)
    assert changed_index[0] < base[0] - 0.3 and changed_index[2] > base[2] + 0.05
    clean, absorbing = [read(folder / f"glass-{stem}.exr") for stem in ("lossless", "absorbing")]
    assert np.array_equal(clean[..., 3], absorbing[..., 3])
    delta = clean[..., :3] - absorbing[..., :3]
    assert np.min(delta) > -2e-6 and np.min(delta.mean(axis=(0, 1))) > 0.03
    results["reflected_glass_attenuation"] = {
        "minimum_pixel_delta": float(delta.min()), "mean_channel_deltas": delta.mean(axis=(0, 1)).tolist()
    }
    variants = [read(folder / f"wide-{s}.exr") for s in ("rough", "polished", "black")]
    assert all(np.array_equal(variants[0][..., 3], x[..., 3]) for x in variants[1:])
    diff = np.abs(variants[0][..., :3] - variants[1][..., :3])
    assert np.count_nonzero(diff.max(axis=-1) > 0.02) > 1000
    results["wide_changed_pixels_vs_polished"] = int(np.count_nonzero(diff.max(axis=-1) > 0.02))
    for ext in ("exr", "png"):
        assert (folder / f"matched-normal.{ext}").read_bytes() == (folder / f"matched-normal-reordered.{ext}").read_bytes()
    return results


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("folder", type=Path)
    print(json.dumps(verify(cli.parse_args().folder), indent=2))
