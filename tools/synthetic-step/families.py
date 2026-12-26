"""Parametric part families for the synthetic STEP corpus. Every number comes from the parameters
given here. Each family returns the faces of one body and a `truth` dict of closed-form values:
volume (mm³, None where there is no closed form), the axis-aligned box [x0, y0, z0, x1, y1, z1]
(None likewise), the number of faces written, and for plates every hole's axis and diameter.
"""
from __future__ import annotations

import math

from box import box
from stepbuild import Step

Z, X = (0, 0, 1), (1, 0, 0)


def revolve(s: Step, profile, at=(0, 0, 0), rational=False, flip_rim=None):
    """A solid of revolution about z from a profile in (r, z), run from the axis at the bottom,
    out and up, back to the axis at the top (material on the left of travel).

    profile: [(r, z), ("arc", rc, zc, convex), (r, z), ...]: an "arc" item makes the segment from
    the previous point to the next a circular arc about (rc, zc) (a torus band).
    Each rim is one closed edge; a band's rim at the start of its segment runs +theta, at the end
    -theta, which keeps every face's loops anticlockwise about its outward normal.
    rational: write the rims as 9-point rational B-splines instead of circles.
    flip_rim: index of a band whose start rim is written with its orientation inverted (a quirk).
    Returns (faces, truth)."""
    ox, oy, oz = at
    pts, arcs = [], {}
    for item in profile:
        if item[0] == "arc":
            arcs[len(pts) - 1] = item[1:]
        else:
            pts.append(item)
    rims = {}

    def rim(i):
        r, z = pts[i]
        if r == 0:
            return None
        if i not in rims:
            v = s.vertex((ox + r, oy, oz + z))
            c = s.rational_circle((ox, oy, oz + z), r) if rational else s.circle((ox, oy, oz + z), Z, X, r)
            rims[i] = s.edge(v, v, c)
        return rims[i]

    faces, volume = [], 0.0
    rs, zs = [p[0] for p in pts], [p[1] for p in pts]
    for i, (rc, zc, convex) in arcs.items():
        (r0, z0), (r1, z1) = pts[i], pts[i + 1]
        rho = math.hypot(r0 - rc, z0 - zc)
        t0, t1 = math.atan2(z0 - zc, r0 - rc), math.atan2(z1 - zc, r1 - rc)
        dth = (t1 - t0 + math.pi) % (2 * math.pi) - math.pi
        for k in range(4):  # the arc's extremes along r and z, where it passes them
            t = k * math.pi / 2
            if 0 < ((t - t0) * (1 if dth > 0 else -1)) % (2 * math.pi) < abs(dth):
                rs.append(rc + rho * math.cos(t))
                zs.append(zc + rho * math.sin(t))
    rmax = max(rs)
    for i in range(len(pts) - 1):
        (r0, z0), (r1, z1) = pts[i], pts[i + 1]
        a, b = rim(i), rim(i + 1)
        loops = []
        if a is not None:
            fw = True if flip_rim != i else False
            loops.append((s.loop([(a, fw)]), True))
        if b is not None:
            loops.append((s.loop([(b, False)]), True))
        dr, dz = r1 - r0, z1 - z0
        n_out = (dz, -dr)
        if i in arcs:
            rc, zc, convex = arcs[i]
            rho = math.hypot(r0 - rc, z0 - zc) if r0 != rc or z0 != zc else math.hypot(r1 - rc, z1 - zc)
            surf = s.sphere((ox, oy, oz + zc), Z, X, rho) if rc == 0 else s.torus((ox, oy, oz + zc), Z, X, rc, rho)
            same = bool(convex)
            # Pappus: the area between the chord and the arc, swept, plus the chord's frustum below.
            t0, t1 = math.atan2(z0 - zc, r0 - rc), math.atan2(z1 - zc, r1 - rc)
            dth = (t1 - t0 + math.pi) % (2 * math.pi) - math.pi
            seg_area = 0.5 * rho * rho * (abs(dth) - math.sin(abs(dth)))
            cent = 4 * rho * math.sin(abs(dth) / 2) ** 3 / (3 * (abs(dth) - math.sin(abs(dth))))
            mid = math.atan2((z0 + z1) / 2 - zc, (r0 + r1) / 2 - rc)
            rbar = rc + cent * math.cos(mid)
            volume += (1 if convex else -1) * 2 * math.pi * rbar * seg_area
        elif dz == 0:
            surf = s.plane((ox, oy, oz + z0), (0, 0, 1 if dr < 0 else -1), X)
            same = True
        elif dr == 0:
            surf = s.cylinder((ox, oy, oz), Z, X, r0)
            same = n_out[0] > 0
        else:
            up = 1 if (dr > 0) == (dz > 0) else -1          # cone axis along the widening
            alpha = math.atan2(abs(dr), abs(dz))
            base_z = z0 if r0 < r1 else z1
            surf = s.cone((ox, oy, oz + base_z), (0, 0, up), X, min(r0, r1), alpha)
            nat = (math.cos(alpha), -up * math.sin(alpha))
            same = n_out[0] * nat[0] + n_out[1] * nat[1] > 0
        # Frustum volume under the chord (Pappus on the trapezoid between the chord and the axis).
        volume += math.pi * dz * (r0 * r0 + r0 * r1 + r1 * r1) / 3 * (1 if True else 0)
        faces.append(s.face(loops, surf, same=same, outer_first=False))
    bbox = [ox - rmax, oy - rmax, oz + min(zs), ox + rmax, oy + rmax, oz + max(zs)]
    return faces, {"volume_mm3": abs(volume), "bbox_mm": bbox, "faces": len(faces)}


def box_bbox(L, W, H, at):
    return [at[0], at[1], at[2], at[0] + L, at[1] + W, at[2] + H]


def plate_with_holes(s: Step, L, W, T, holes, at=(0, 0, 0)):
    """An L x W x T plate with through holes [(x, y, d)] along z."""
    ox, oy, oz = at
    top_loops, bottom_loops, walls = [], [], []
    for (hx, hy, d) in holes:
        r = d / 2
        vt, vb = s.vertex((ox + hx + r, oy + hy, oz + T)), s.vertex((ox + hx + r, oy + hy, oz))
        et = s.edge(vt, vt, s.circle((ox + hx, oy + hy, oz + T), Z, X, r))
        eb = s.edge(vb, vb, s.circle((ox + hx, oy + hy, oz), Z, X, r))
        top_loops.append((s.loop([(et, False)]), True))
        bottom_loops.append((s.loop([(eb, True)]), True))
        wall = s.cylinder((ox + hx, oy + hy, oz), Z, X, r)
        walls.append(s.face([(s.loop([(et, True)]), True), (s.loop([(eb, False)]), True)], wall, same=False, outer_first=False))
    faces = box(s, L, W, T, inner_for=lambda n: top_loops if n == "top" else bottom_loops if n == "bottom" else [], at=at)
    vol = L * W * T - sum(math.pi * (d / 2) ** 2 * T for _, _, d in holes)
    return faces + walls, {"volume_mm3": vol, "bbox_mm": box_bbox(L, W, T, at), "faces": len(faces) + len(walls),
                           "holes": [{"x": ox + x, "y": oy + y, "z0": oz, "z1": oz + T, "d": d, "axis": [0, 0, 1]} for x, y, d in holes]}


def spline_top_block(s: Step, L, W, H, bulge=0.0, n=4, at=(0, 0, 0), dollar_edges=False):
    """A block whose top is one bicubic B-spline patch of n x n poles; bulge lifts the inner poles
    (0 = flat; the volume is then exact). dollar_edges writes the top's x edges with no curve."""
    ox, oy, oz = at

    def surface_for(name, corners):
        if name != "top":
            return None
        grid = [[(ox + L * i / (n - 1), oy + W * j / (n - 1),
                  oz + H + (bulge if 0 < i < n - 1 and 0 < j < n - 1 else 0.0)) for j in range(n)] for i in range(n)]
        inner = [0.0] + [k / (n - 3) for k in range(1, n - 3)] + [1.0] if n > 4 else [0.0, 1.0]
        mults = (4,) + (1,) * (len(inner) - 2) + (4,)
        return s.bspline_surface(3, 3, grid, mults, mults, inner, inner)

    def curve_for(a, b, pa, pb):
        if dollar_edges and pa[2] == oz + H and pb[2] == oz + H and pa[1] == pb[1]:
            return None
        return ...
    faces = box(s, L, W, H, surface_for, curve_for, at=at)
    # The top's highest point: the inner poles' basis functions sum to (1 - N0 - Nn) in each
    # direction, at most 3/4 for a Bezier patch (n = 4, at the middle) and 1 for n > 4 (a clamped
    # uniform knot vector leaves the middle outside the end functions' support).
    top = H + bulge * (0.75 ** 2 if n == 4 else 1.0)
    return faces, {"volume_mm3": L * W * H if bulge == 0 else None, "bbox_mm": box_bbox(L, W, top, at), "faces": len(faces)}


def bezier_edge_box(s: Step, L, W, H, at=(0, 0, 0)):
    """A box whose 12 edges are straight cubic Beziers (as some writers give every edge)."""
    def curve_for(a, b, pa, pb):
        return s.bspline_curve(3, [tuple(pa[k] + (pb[k] - pa[k]) * t / 3 for k in range(3)) for t in range(4)], (4, 4), (0.0, 1.0))
    return box(s, L, W, H, curve_for=curve_for, at=at), {"volume_mm3": L * W * H, "bbox_mm": box_bbox(L, W, H, at), "faces": 6}


def plain_box(s: Step, L, W, H, at=(0, 0, 0)):
    return box(s, L, W, H, at=at), {"volume_mm3": L * W * H, "bbox_mm": box_bbox(L, W, H, at), "faces": 6}


def box_with_void(s: Step, L, W, H, v, at=(0, 0, 0)):
    """An L x W x H box with a closed cubic void of side v at its centre (BREP_WITH_VOIDS)."""
    outer = box(s, L, W, H, at=at)
    inner = box(s, v, v, v, at=(at[0] + (L - v) / 2, at[1] + (W - v) / 2, at[2] + (H - v) / 2))
    return {"faces": outer, "voids": [inner]}, {"volume_mm3": L * W * H - v ** 3, "bbox_mm": box_bbox(L, W, H, at), "faces": 12}


def open_sheet(s: Step, L, W, H, at=(0, 0, 0)):
    """Three faces of a box as an open shell (a surface model, no volume)."""
    faces = box(s, L, W, H, at=at)
    return {"open": faces[:3]}, {"volume_mm3": None, "bbox_mm": box_bbox(L, W, H, at), "faces": 3, "open": True}


def dome(s: Step, R, H, at=(0, 0, 0), rational=False):
    """A cylinder of radius R and height H capped by a hemisphere (a sphere face to the pole)."""
    prof = [(0, 0), (R, 0), (R, H), ("arc", 0, H, True), (0, H + R)]
    return revolve(s, prof, at=at, rational=rational)
