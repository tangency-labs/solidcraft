#!/usr/bin/env python3
"""Independent closed-box oracle for transverse glass/opaque overlap.

Geometry and ordering use exact rational arithmetic; inputs are mm. Glass is
index matched (straight crossings); opaque is ideal black or prescribed
passive specular RGB, not an actual alloy. This code never grants renderer
admission. Coincident surfaces, edge hits and near-seams remain unqualified.
"""
import json
import math
import unittest
from dataclasses import dataclass
from fractions import Fraction as Q


def vec(*xyz):
    if len(xyz) != 3 or any(not isinstance(x, (int, Q)) for x in xyz):
        raise ValueError("use three exact integer or rational coordinates")
    return tuple(Q(x) for x in xyz)


class Unqualified(ValueError):
    """The oracle has no unique supported interface."""


@dataclass(frozen=True)
class Box:
    lo: tuple
    hi: tuple

    def __post_init__(self):
        if not all(a < b for a, b in zip(vec(*self.lo), vec(*self.hi))):
            raise ValueError("closed box must have positive extent on all axes")

    def interval(self, origin, ray):
        """Exact slab interval; face is (axis, outward sign)."""
        starts, ends = [], []
        parallel_face = False
        for k, (p, d, lo, hi) in enumerate(zip(origin, ray, self.lo, self.hi)):
            if not d:
                if not lo <= p <= hi:
                    return None
                parallel_face |= p in (lo, hi)
                continue
            t0, t1 = (Q(lo) - p) / d, (Q(hi) - p) / d
            starts.append((t0, (k, -1)) if d > 0 else (t1, (k, 1)))
            ends.append((t1, (k, 1)) if d > 0 else (t0, (k, -1)))
        t0 = max(t for t, _ in starts)
        t1 = min(t for t, _ in ends)
        if t0 > t1 or t1 <= 0:
            return None
        entry = tuple(f for t, f in starts if t == t0)
        exit_ = tuple(f for t, f in ends if t == t1)
        return t0, t1, entry, exit_, parallel_face


@dataclass(frozen=True)
class Event:
    distance_parameter: Q
    body: str
    entering: bool
    faces: tuple
    grazing: bool


@dataclass(frozen=True)
class Step:
    body: str
    entering: bool
    incident: str
    distance_mm: float
    point: tuple
    outgoing: tuple


@dataclass(frozen=True)
class Result:
    steps: tuple
    glass_mm: float
    returned_rgb: tuple


def _events(glass, opaque, origin, ray):
    events = []
    occupied = {}
    for body, box in (("glass", glass), ("opaque", opaque)):
        hit = box.interval(origin, ray)
        occupied[body] = False
        if hit is None:
            continue
        a, b, near, far, parallel = hit
        occupied[body] = a <= 0 < b and not parallel
        if a > 0:
            events.append(Event(a, body, True, near, parallel or a == b))
        if b > 0 and a != b:
            # For a ray starting on and running along a boundary, the
            # forward endpoint is also ambiguous.
            events.append(Event(b, body, False, far, parallel))
    return sorted(events, key=lambda e: e.distance_parameter), occupied


def trace(glass, opaque, origin, direction, sigma, rho, margin_mm=Q(1, 100000)):
    """Return throughput of one prescribed path to the environment.

    Opaque ownership intercepts the path at its *first* entry, rather than
    permitting a later glass exit to win. Reflection leaves the ray in its
    incident medium. Distances are rational t converted to Euclidean mm
    only for Beer attenuation. This bounded oracle does not bend glass rays.
    """
    origin, ray = vec(*origin), vec(*direction)
    sigma, rho = tuple(sigma), tuple(rho)
    if not any(ray) or len(sigma) != 3 or len(rho) != 3:
        raise ValueError("direction or RGB size")
    if any(not math.isfinite(s) or s < 0 for s in sigma):
        raise ValueError("nonnegative finite extinction required")
    if any(not math.isfinite(r) or not 0 <= r <= 1 for r in rho):
        raise ValueError("reflectance must be passive")
    if not isinstance(margin_mm, (int, Q)) or margin_mm <= 0:
        raise ValueError("use a positive exact seam margin")
    for box in (glass, opaque):
        if all(a <= p <= b for p, a, b in zip(origin, box.lo, box.hi)) and any(
            p in (a, b) for p, a, b in zip(origin, box.lo, box.hi)
        ):
            raise Unqualified("initial ray starts on a boundary")

    expected_glass = None
    steps, lengths = [], []
    weight = (1.0, 1.0, 1.0)
    for _ in range(8):
        events, occupied = _events(glass, opaque, origin, ray)
        inside = occupied["glass"]
        if occupied["opaque"]:
            raise Unqualified("incident path starts inside opaque material")
        if expected_glass is not None and inside != expected_glass:
            raise Unqualified("outgoing open interval changes incident medium")
        if not events:
            if inside:
                raise Unqualified("missing glass exit")
            break
        first = events[0]
        if first.grazing or len(first.faces) != 1:
            raise Unqualified("grazing, edge or corner interface")
        norm2 = sum(v * v for v in ray)
        if len(events) > 1:
            gap = events[1].distance_parameter - first.distance_parameter
            if gap * gap * norm2 <= margin_mm * margin_mm:
                raise Unqualified("coincident or sub-margin interfaces")
        # No epsilon offset: exact points and forward open intervals.
        distance = float(first.distance_parameter) * math.sqrt(float(norm2))
        if inside:
            lengths.append(distance)
        origin = tuple(p + first.distance_parameter * d for p, d in zip(origin, ray))
        incident = "glass" if inside else "air"
        if first.body == "opaque":
            if not first.entering:
                raise Unqualified("unpaired opaque exit")
            expected_glass = inside
            k, _ = first.faces[0]
            ray = tuple(-d if i == k else d for i, d in enumerate(ray))
            weight = tuple(a * b for a, b in zip(weight, rho))
        else:
            if first.entering == inside:
                raise Unqualified("inconsistent glass transition")
            expected_glass = first.entering
        steps.append(Step(first.body, first.entering, incident, distance, origin, ray))
        if not any(weight):
            break
    else:
        raise Unqualified("path event limit reached")
    total = math.fsum(lengths)
    return Result(tuple(steps), total, tuple(r * math.exp(-s * total) for s, r in zip(sigma, weight)))


GLASS = Box(vec(-3, -4, -4), vec(4, 4, 4))
OPAQUE = Box(vec(0, -2, -2), vec(6, 2, 2))
SIGMA = (0.25, 0.5, 1.0)
RHO = (0.25, 0.5, 0.75)


def controls():
    a = trace(GLASS, OPAQUE, vec(-5, 0, 0), vec(1, 0, 0), SIGMA, RHO)
    b = trace(GLASS, OPAQUE, vec(8, 0, 0), vec(-1, 0, 0), SIGMA, RHO)
    c = trace(GLASS, OPAQUE, vec(-5, -1, 0), vec(1, Q(1, 2), 0), SIGMA, RHO)
    return a, b, c


def sweep():
    # Independent one-dimensional distances for this box layout. Avoid exact
    # y/z rim coordinates in the witness; those are held out as refusals.
    crossings, bypasses = 0, 0
    worst = 0.0
    offset = [Q(i, 8) for i in range(-31, 32) if abs(i) != 16]
    for y in offset:
        for z in offset:
            blocked = abs(y) < 2 and abs(z) < 2
            record = trace(GLASS, OPAQUE, vec(-5, y, z), vec(1, 0, 0), SIGMA, RHO)
            want = 6 if blocked else 7
            scale = RHO if blocked else (1.0,) * 3
            want_rgb = tuple(r * math.exp(-s * want) for s, r in zip(SIGMA, scale))
            if record.glass_mm != want or (len(record.steps) != (3 if blocked else 2)):
                raise AssertionError("independent axial path mismatch")
            worst = max(worst, *(abs(a - b) for a, b in zip(want_rgb, record.returned_rgb)))
            crossings += blocked
            bypasses += not blocked
    return dict(crossings=crossings, bypasses=bypasses, maximum_rgb_error=worst)


class TestContact(unittest.TestCase):
    def test_exact_transverse_volume_and_entry_order(self):
        overlap = [min(a, b) - max(c, d) for a, b, c, d in zip(GLASS.hi, OPAQUE.hi, GLASS.lo, OPAQUE.lo)]
        self.assertEqual(overlap, [4, 4, 4])
        a, b, _ = controls()
        self.assertEqual([(s.body, s.entering, s.incident) for s in a.steps],
                         [("glass", True, "air"), ("opaque", True, "glass"), ("glass", False, "glass")])
        self.assertEqual(a.steps[1].point, vec(0, 0, 0))
        self.assertEqual(a.steps[1].outgoing, vec(-1, 0, 0))
        self.assertEqual(a.glass_mm, 6)
        self.assertEqual(len(b.steps), 1)
        self.assertEqual(b.steps[0].incident, "air")
        self.assertEqual(b.returned_rgb, RHO)

    def test_oblique_reflection_counts_both_segments(self):
        _, _, c = controls()
        self.assertAlmostEqual(c.glass_mm, 6 * math.sqrt(1.25), 14)
        self.assertEqual(c.steps[1].outgoing, vec(-1, Q(1, 2), 0))
        back = c.steps[-1].point
        self.assertEqual(back, vec(-3, Q(3, 1), 0))

    def test_inside_origin_and_black_terminate_on_entry(self):
        a = trace(GLASS, OPAQUE, vec(-1, 0, 0), vec(1, 0, 0), SIGMA, (0, 0, 0))
        self.assertEqual(a.glass_mm, 1)
        self.assertEqual(len(a.steps), 1)
        self.assertEqual(a.returned_rgb, (0.0, 0.0, 0.0))
        with self.assertRaisesRegex(Unqualified, "inside opaque"):
            trace(GLASS, OPAQUE, vec(1, 0, 0), vec(1, 0, 0), SIGMA, RHO)

    def test_tied_and_uncertain_events_refuse(self):
        for x in (-3, -3 + Q(1, 1000000)):
            o = Box(vec(x, -2, -2), vec(6, 2, 2))
            with self.assertRaisesRegex(Unqualified, "coincident or sub-margin"):
                trace(GLASS, o, vec(-5, 0, 0), vec(1, 0, 0), SIGMA, RHO)
        with self.assertRaisesRegex(Unqualified, "grazing"):
            trace(GLASS, OPAQUE, vec(-5, 2, 0), vec(1, 0, 0), SIGMA, RHO)
        with self.assertRaisesRegex(Unqualified, "corner"):
            trace(GLASS, OPAQUE, vec(-5, -6, -6), vec(1, 1, 1), SIGMA, RHO)
        with self.assertRaisesRegex(Unqualified, "starts on a boundary"):
            trace(GLASS, OPAQUE, vec(-3, 0, 0), vec(1, 0, 0), SIGMA, RHO)

    def test_exact_direction_reparameterization_and_translation(self):
        src, ray = vec(-5, -1, 0), vec(1, Q(1, 2), 0)
        ref = trace(GLASS, OPAQUE, src, ray, SIGMA, RHO)
        shift = vec(1000000, -2048, 12)
        add = lambda u, v: tuple(x + y for x, y in zip(u, v))
        shifted = lambda b: Box(add(b.lo, shift), add(b.hi, shift))
        trial = trace(shifted(GLASS), shifted(OPAQUE), add(src, shift),
                      tuple(v * 16 for v in ray), SIGMA, RHO)
        self.assertEqual(trial.returned_rgb, ref.returned_rgb)
        self.assertEqual(tuple(s.point for s in trial.steps), tuple(add(s.point, shift) for s in ref.steps))

    def test_axial_holdout_sweep(self):
        self.assertEqual(sweep(), dict(crossings=961, bypasses=2760, maximum_rgb_error=0.0))


if __name__ == "__main__":
    import sys

    if sys.argv[1:] == ["--receipt"]:
        a, b, c = controls()
        print(json.dumps({
            "scope": "exact rational closed-box geometry, scalar Beer transport and passive specular witness",
            "source_geometry_or_scene_changed": False,
            "original_opus_rendered": False,
            "index_matched_glass": True,
            "inside_reflection": {"glass_mm": a.glass_mm, "returned_rgb": a.returned_rgb},
            "exterior_reflection": {"glass_mm": b.glass_mm, "returned_rgb": b.returned_rgb},
            "oblique_reflection": {"glass_mm": c.glass_mm, "returned_rgb": c.returned_rgb},
            "axial_holdout": sweep(),
        }, indent=2))
    else:
        unittest.main()
