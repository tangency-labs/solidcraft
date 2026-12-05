#!/usr/bin/env python3
"""Independent 2-D cylindrical-mirror fold-caustic reference.

Unit radius, perfect specular reflection, uniform flux per projected
aperture width. No solid-angle, Fresnel or 3-D throughput claims.
"""
import argparse
import json
import math
import operator


class FoldMirror:
    receiver_y = 0.4
    half_angle = 0.64

    @property
    def aperture(self):
        return math.sin(self.half_angle)

    def intercept(self, theta):
        c = math.cos(theta)
        return math.sin(theta) * (2 * (1 - self.receiver_y) * c - 1) / (2 * c * c - 1)

    def slope_numerator(self, theta):
        c = math.cos(theta)
        return 2 * (1 - self.receiver_y) - c * (3 - 2 * c * c)

    @staticmethod
    def inverse(func, value, lo, hi):
        """Invert the stated monotone branch, clipping at its endpoints."""
        first, last = func(lo), func(hi)
        if first > last:
            return FoldMirror.inverse(lambda x: -func(x), -value, lo, hi)
        if value <= first:
            return lo
        if value >= last:
            return hi
        for _ in range(52):
            mid = (lo + hi) / 2
            if func(mid) < value:
                lo = mid
            else:
                hi = mid
        return (lo + hi) / 2

    def branches(self):
        # On this aperture cos(theta) > 1/sqrt(2), so the numerator
        # strictly decreases on the positive half. There is one fold
        # there and its mirrored counterpart; no root scan is needed.
        assert 0 < self.half_angle < math.pi / 4
        assert self.receiver_y > 1 - math.cos(self.half_angle)
        assert self.slope_numerator(0) > 0 > self.slope_numerator(self.half_angle)
        fold = self.inverse(self.slope_numerator, 0, 0, self.half_angle)
        return ((-self.half_angle, -fold), (-fold, fold), (fold, self.half_angle))

    def pull_flux(self, edges, branches):
        # Integrate each preimage interval before combining the branches.
        # This is finite at a fold even though point density diverges.
        result = [0.0] * (len(edges) - 1)
        for lo, hi in branches:
            preimages = [math.sin(self.inverse(self.intercept, x, lo, hi)) for x in edges]
            for i, (a, b) in enumerate(zip(preimages, preimages[1:])):
                result[i] += abs(b - a) / (2 * self.aperture)
        return result

    def forward_intercept(self, x):
        # Independently derive the collision normal in Cartesian geometry
        # and reflect the downward unit ray using dot products.
        ny = -math.sqrt(1 - x * x)
        y = 1 + ny
        dot = -ny
        rx, ry = -2 * dot * x, -1 - 2 * dot * ny
        assert ry > 0 and self.receiver_y >= y
        return x + (self.receiver_y - y) * rx / ry

    def forward_flux(self, edges, count):
        """Deterministic equal-flux aperture sampling; no inversion/Jacobian."""
        import bisect

        bins = [0] * (len(edges) - 1)
        missed = 0
        for i in range(count):
            incident = self.aperture * (2 * (i + 0.5) / count - 1)
            receiver = self.forward_intercept(incident)
            pixel = bisect.bisect_right(edges, receiver) - 1
            if 0 <= pixel < len(bins):
                bins[pixel] += 1
            else:
                missed += 1
        return [v / count for v in bins], missed


def evaluate(pixel_count, sample_count):
    pixel_count, sample_count = map(operator.index, (pixel_count, sample_count))
    if pixel_count < 2 or sample_count < 1:
        raise ValueError("need at least two bins and one aperture sample")
    mirror = FoldMirror()
    edges = [0.24 * (2 * i / pixel_count - 1) for i in range(pixel_count + 1)]
    branches = mirror.branches()
    reference = mirror.pull_flux(edges, branches)
    central = mirror.pull_flux(edges, branches[1:2])
    forward, lost = mirror.forward_flux(edges, sample_count)
    return {
        "receiver_bins": pixel_count,
        "forward_rays": sample_count,
        "forward_outside_receiver": lost,
        "all_branches_flux": math.fsum(reference),
        "central_branch_flux": math.fsum(central),
        "one_branch_missing_fraction": math.fsum(reference) - math.fsum(central),
        "all_branches_vs_forward_max_bin_abs": max(abs(a - b) for a, b in zip(reference, forward)),
        "all_branches_vs_forward_l1": math.fsum(abs(a - b) for a, b in zip(reference, forward)),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bins", type=int, default=128)
    parser.add_argument("--rays", type=int, default=262144)
    args = parser.parse_args()
    print(json.dumps(evaluate(args.bins, args.rays), indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
