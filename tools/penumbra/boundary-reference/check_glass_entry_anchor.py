"""Reproduce the grazing-entry anchor on a private native toroid/support pair.

This checks the represented ray against an independent exact first event. It
runs neither the contact shader nor the film; it outputs scalar errors only.
"""
import argparse
from fractions import Fraction
from pathlib import Path

from certified_bvh import CertifiedBvh
from probe_process import probe_process
from run_deferred_glass_wavefront import PATH_BYTES, path_ray
from run_native_camera_grid import fitted, request, verify
from run_native_inside_hop import exact_plane_ids
from run_retained_absorber import read_mesh, snapshot


def check(probe, glass, opaque, ordinal, pixel, *, ior, error_limit):
    errors = []
    for reverse in (False, True):
        geometry, tree = snapshot(glass, opaque, reverse, ior=ior)
        geometry = exact_plane_ids(geometry)
        layout = CertifiedBvh(geometry, tree)
        source = fitted(glass, opaque, True, "sobol")
        samples, command = request(source, (0, 0, 12, 10), ordinal, geometry, tree)
        with probe_process([probe, "--camera-bounce"]) as process:
            output, _ = process.communicate(command, timeout=45)
        if process.returncode:
            raise ValueError("native camera probe failed")
        start = 2 * len(samples) * PATH_BYTES + 4 * (1 + len(samples))
        _, _, base, kinds = verify(samples, layout, output[:start])
        if kinds[pixel] != "glass-entry":
            raise ValueError("expected an independently certified glass entry")
        event = layout.first_event(path_ray(base[pixel][0])).event
        index = next(i for i, sample in enumerate(samples) if sample.film_index == pixel)
        lower = start + index * PATH_BYTES
        after = path_ray(output[lower:lower+PATH_BYTES])
        errors.append(max(abs(a-b) for a,b in zip(event.point, after.origin, strict=True)))
    return errors, max(errors) <= error_limit


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("glass", type=Path)
    parser.add_argument("opaque", type=Path)
    parser.add_argument("--ordinal", type=int, default=11)
    parser.add_argument("--pixel", type=int, default=29)
    parser.add_argument("--glass-ior", type=float, default=1.54)
    parser.add_argument("--max-error-mm", type=Fraction, default=Fraction("1e-8"))
    args = parser.parse_args()
    if not (0 <= args.ordinal < 2**32 and 0 <= args.pixel < 120 and 0 < args.max_error_mm < 1):
        parser.error("invalid sample, pixel or error limit")
    errors, passed = check(args.probe, read_mesh(args.glass), read_mesh(args.opaque),
                           args.ordinal, args.pixel, ior=args.glass_ior,
                           error_limit=args.max_error_mm)
    for reverse, error in enumerate(errors):
        print(f"sample={args.ordinal} pixel={args.pixel} reversed={reverse} error_mm={float(error):.11g}")
    if not passed:
        parser.exit(1, "Entry anchor exceeded the independent regression limit.\n")


if __name__ == "__main__":
    main()
