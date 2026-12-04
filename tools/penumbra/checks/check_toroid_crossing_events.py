#!/usr/bin/env python3
"""Independent exact event oracle for retained PENCERT1 glass/opaque meshes.

Inputs are optional, local-only triangle streams in world millimetres. Output
contains only aggregate evidence; never points or triangle/face identifiers.
The oracle measures straight incident segments, not refracted GPU transport.
"""
import argparse
from collections import Counter
from fractions import Fraction
import json
import math
from pathlib import Path
import struct


def load(path):
    data = path.read_bytes()
    if data[:8] != b"PENCERT1" or len(data) <= 8 or (len(data) - 8) % 36:
        raise ValueError("invalid PENCERT1 world32 triangle stream")
    triangles = []
    for row in struct.iter_unpack("<9f", data[8:]):
        if not all(map(math.isfinite, row)):
            raise ValueError("nonfinite coordinate")
        triangles.append(tuple(tuple(map(Fraction, row[i:i + 3])) for i in (0, 3, 6)))
    return triangles


def integerize(a, b):
    scale = math.lcm(*(x.denominator for mesh in (a, b) for tri in mesh for p in tri for x in p))
    return scale, [tuple(tuple(int(x * scale) for x in p) for p in t) for t in a], [
        tuple(tuple(int(x * scale) for x in p) for p in t) for t in b]


def audit_faces(mesh):
    edges = Counter()
    for a, b, c in mesh:
        if len({a, b, c}) != 3:
            raise ValueError("degenerate face")
        for u, v in ((a, b), (b, c), (c, a)):
            edges[(u, v)] += 1
    if any(n != 1 or edges[(v, u)] != 1 for (u, v), n in edges.items()):
        raise ValueError("mesh is not a closed consistently wound edge manifold")
    volume6 = sum(
        a[0] * (b[1]*c[2] - b[2]*c[1]) + a[1] * (b[2]*c[0] - b[0]*c[2])
        + a[2] * (b[0]*c[1] - b[1]*c[0]) for a, b, c in mesh
    )
    if volume6 <= 0:
        raise ValueError("mesh has nonpositive oriented volume")


def orient(a, b, c):
    return (b[0] - a[0])*(c[1] - a[1]) - (b[1] - a[1])*(c[0] - a[0])


def project(mesh, axis, shear):
    # (u,v,axis) is a cyclic permutation, preserving orientation.
    u, v = (axis + 1) % 3, (axis + 2) % 3
    result = []
    for tri in mesh:
        p = tuple((w[u] - shear[0]*w[axis], w[v] - shear[1]*w[axis], w[axis]) for w in tri)
        a, b, c = p
        xs, ys, _ = zip(*p)
        result.append((min(xs), max(xs), min(ys), max(ys), a, b, c, orient(a, b, c)))
    return result


def events(projected, q, sign):
    hits = []
    for lo, hi, bottom, top, a, b, c, area in projected:
        if not (lo <= q[0] <= hi and bottom <= q[1] <= top):
            continue
        if area == 0:
            # Even a possibly coplanar ray is conservatively not qualified.
            if orient(a, b, q) == orient(b, c, q) == orient(c, a, q) == 0:
                return None
            continue
        w = (orient(b, c, q), orient(c, a, q), orient(a, b, q))
        if any(s * area < 0 for s in w):
            continue
        if any(s == 0 for s in w):
            return None
        x = Fraction(w[0]*a[2] + w[1]*b[2] + w[2]*c[2], area)
        hits.append((sign*x, sign*area < 0))
    hits.sort()
    # Full per-shell occupancy from negative infinity, independently of
    # what the other mesh does. Reject duplicated or nonalternating events.
    if len(hits) % 2:
        return None
    if any(entering != (i % 2 == 0) or (i and t <= hits[i-1][0])
           for i, (t, entering) in enumerate(hits)):
        return None
    return hits


def classify(g, o):
    if g is None or o is None:
        return "edge_tangent_or_winding_unresolved", None
    if not o:
        return ("glass_only" if g else "empty"), None
    t = o[0][0]
    if any(t == s for s, _ in g):
        return "exact_contact_unresolved", None
    prior = [s for s, _ in g if s < t]
    if len(prior) % 2:
        return "glass_then_opaque_inside_glass", (prior[-1], t)
    return ("opaque_after_glass_exit" if prior else "opaque_first_in_air"), None


def winding(mesh, point):
    # Independent floating solid-angle check at interval midpoint; not
    # used to place the exact intersection or to decide event ties.
    angles = []
    for tri in mesh:
        a, b, c = (tuple(float(v[i]) - point[i] for i in range(3)) for v in tri)
        def dot(u, v):
            return sum(x*y for x, y in zip(u, v))
        la, lb, lc = (math.sqrt(dot(u, u)) for u in (a, b, c))
        cross = (b[1]*c[2] - b[2]*c[1], b[2]*c[0] - b[0]*c[2], b[0]*c[1] - b[1]*c[0])
        angles.append(2*math.atan2(dot(a, cross), la*lb*lc + dot(a, b)*lc
                                  + dot(b, c)*la + dot(c, a)*lb))
    return math.fsum(angles)/(4*math.pi)


def box(x0, x1):
    p = [(x, y, z) for z in (0, 4) for y in (0, 4) for x in (x0, x1)]
    quads = [(0, 2, 3, 1), (4, 5, 7, 6), (0, 1, 5, 4),
             (2, 6, 7, 3), (0, 4, 6, 2), (1, 3, 7, 5)]
    return [t for a, b, c, d in quads for t in ((p[a], p[b], p[c]), (p[a], p[c], p[d]))]


def controls():
    g = box(0, 4)
    for m in (g, box(2, 5)):
        audit_faces(m)
    for shear in ((0, 0), (Fraction(1, 4), Fraction(1, 8))):
        q = (Fraction(1, 3), Fraction(1, 2))
        ge = events(project(g, 0, shear), q, 1)
        for lo, hi, expected in ((2, 5, ("glass_then_opaque_inside_glass", (0, 2))),
                                 (5, 6, ("opaque_after_glass_exit", None)),
                                 (-2, -1, ("opaque_first_in_air", None)),
                                 (4, 6, ("exact_contact_unresolved", None))):
            assert classify(ge, events(project(box(lo, hi), 0, shear), q, 1)) == expected
        assert classify(ge, []) == ("glass_only", None)
    assert events(project(g, 0, (0, 0)), (0, 0), 1) is None


def cohort(glass, opaque, n):
    scale, glass, opaque = integerize(glass, opaque)
    for mesh in (glass, opaque):
        audit_faces(mesh)
    counts, lengths = Counter(), []
    verified_before = verified_after = 0
    families = 0
    for axis in range(3):
        for shear in ((0, 0), (Fraction(1, 8), Fraction(-1, 4))):
            gs, os = project(glass, axis, shear), project(opaque, axis, shear)
            # Finite projected AABB of the original cradle only; no shrink,
            # selection by chosen hits, or perturbation of source geometry.
            u0, u1 = min(r[0] for r in os), max(r[1] for r in os)
            v0, v1 = min(r[2] for r in os), max(r[3] for r in os)
            for sign in (-1, 1):
                families += 1
                family = []
                for i in range(n):
                    for j in range(n):
                        q = (u0 + (u1-u0)*Fraction(2*i+1, 2*n), v0 + (v1-v0)*Fraction(2*j+1, 2*n))
                        ge, oe = events(gs, q, sign), events(os, q, sign)
                        status, interval = classify(ge, oe)
                        counts[status] += 1
                        if interval:
                            a, b = interval
                            lengths.append(float((b-a)/scale)*math.hypot(1, *shear))
                            next_glass_exit = next(t for t, _ in ge if t > b)
                            # Immediately after the first opaque boundary,
                            # both interiors extend to the earlier next exit.
                            c = min(next_glass_exit, oe[1][0])
                            family.append((a, b, c, q))
                # Independently check up to three deterministic positive
                # intervals per family, on both sides of the opaque event.
                for k in sorted({0, len(family)//2, len(family)-1}) if family else ():
                    a, b, c, q = family[k]
                    for s, target_g, target_o in (((a+b)/2, 1, 0), ((b+c)/2, 1, 1)):
                        x = sign*s
                        coords = [None]*3
                        coords[axis] = float(x)
                        coords[(axis+1)%3] = float(q[0] + shear[0]*x)
                        coords[(axis+2)%3] = float(q[1] + shear[1]*x)
                        if abs(winding(glass, coords)-target_g) > 1e-6 or abs(winding(opaque, coords)-target_o) > 1e-6:
                            raise ValueError("independent midpoint occupancy disagreement")
                        if target_o:
                            verified_after += 1
                        else:
                            verified_before += 1
    if not lengths or not verified_before or verified_before != verified_after:
        raise ValueError("no qualified interior opaque contact rays in this cohort")
    return {"controls": "pass", "ray_families": families, "rays": families*n*n,
            "classification": dict(sorted(counts.items())), "midpoints_verified_before": verified_before,
            "midpoints_verified_after": verified_after,
            "incident_straight_glass_length_mm": {"min": min(lengths), "max": max(lengths)}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--retained", nargs=2, type=Path, metavar=("GLASS", "OPAQUE"))
    parser.add_argument("--grid", type=int, default=13)
    args = parser.parse_args()
    if not 3 <= args.grid <= 33:
        parser.error("--grid must be between 3 and 33")
    controls()
    result = cohort(*(load(p) for p in args.retained), args.grid) if args.retained else {"controls": "pass"}
    print(json.dumps(result, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
