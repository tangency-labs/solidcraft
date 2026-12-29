#!/usr/bin/env python3
"""Everyday parts with a volume worked out by formula, for comparing two kernels (#42580).

Usage: parts.py OUT [--per-family N]

Writes OUT/<family>/<number>/{recipe,expected}.json, the format of tests/kernel-cases, so
`solidcraft-cli kernel-cases` runs and grades them on any build. The parts are the same in every run:
each draws its sizes from its own name. No number comes from a kernel: each family's `method` says
how its volume is worked out. No count of faces or edges is asked for, since a right shape may be cut
into other faces. The volume may be off by a thousandth of what the part's own feature (a round, a
hole) takes or adds, so a feature that is missing on a large block is not missed.
"""
import argparse
import json
import math
import random
from pathlib import Path

PI = math.pi
Q = 1 - PI / 4  # the area between a square corner and a quarter circle of radius 1
CUBE = 5 / 3 - PI / 2  # the integral of the round's inset squared, for radius 1
FAMILIES = {}


def family(method):
    def add(f):
        FAMILIES[f.__name__] = (f, method)
        return f
    return add


class Draw:
    """The sizes of one part. `size` is its overall size, 2 to 1000 mm, evenly spread over the decades."""

    def __init__(self, name):
        self.r = random.Random(name)
        self.size = self.sig(10 ** self.r.uniform(0.3, 3.0))

    @staticmethod
    def sig(x):
        return float(f"{x:.4g}")

    def of(self, lo, hi, base=None):
        return self.sig(self.r.uniform(lo, hi) * (self.size if base is None else base))

    def block(self):
        return self.of(0.4, 1), self.of(0.3, 0.9), self.of(0.15, 0.7)

    def pick(self, *options):
        return self.r.choice(options)


def cmd(name, /, **params):
    return {"command": name, "params": params}


def box(l, w, h, at=(0, 0, 0), **k):
    return cmd("solid.box", corner=list(at), length=l, width=w, height=h, **k)


def cyl(r, h, at=(0, 0, 0), axis="Z", **k):
    return cmd("solid.cylinder", radius=r, height=h, base=list(at), axis=axis, **k)


CUT = {"operation": "cut", "targets": ["B"]}
JOIN = {"operation": "join", "targets": ["B"]}
B = {"body_name": "B"}


def sketch(draws, name="S", plane="XY", **k):
    return [cmd("sketch.create", plane=plane, name=name, **k), *draws, cmd("sketch.finish")]


def poly(points, **k):
    return cmd("sketch.line", points=[list(p) for p in points], closed=True, infer=False, **k)


def rect(x0, y0, x1, y1):
    return cmd("sketch.rectangle.two_point", p0=[x0, y0], p1=[x1, y1])


def circle(x, y, r):
    return cmd("sketch.circle.center", center=[x, y], radius=r)


def shoelace(p):
    """Area and centroid x of a polygon."""
    a = cx = 0.0
    for (x0, y0), (x1, y1) in zip(p, p[1:] + p[:1]):
        c = x0 * y1 - x1 * y0
        a += c / 2
        cx += (x0 + x1) * c / 6
    return abs(a), cx / a


def simpson(f, a, b, n=2000):
    h = (b - a) / n
    return h / 3 * sum(f(a + i * h) * (1 if i in (0, n) else 4 if i % 2 else 2) for i in range(n + 1))


def blend(kind, r, length, turn):
    """What a round of radius r, or a chamfer of r by 45 degrees, takes from a flat face's outline of
    that length, by layers: `length` times the inset less `turn` times its square, over the depth.
    `turn` is pi for an outline without corners (minus pi round a hole), 4 for four sharp ones."""
    first, second = (Q * r**2, CUBE * r**3) if kind == "fillet" else (r**2 / 2, r**3 / 3)
    return length * first - turn * second


def edge(kind, points, r, **k):
    size = {"radius": r} if kind == "fillet" else {"distance": r}
    return cmd("solid." + kind, edges=[list(p) for p in points], body="B", **size, **k)


def bounds(x0, y0, z0, x1, y1, z1):
    return {"min": [x0, y0, z0], "max": [x1, y1, z1]}


def rim(r, z, t):
    return [r * math.cos(t), r * math.sin(t), z]


# Each part: commands, volume, box round it (or None), the volume of its feature, bodies.

@family("shoelace area times the height")
def extrude_polygon(d):
    n, h = d.r.randint(3, 9), d.of(0.05, 0.8)
    a0 = d.r.uniform(0, 2 * PI / n)
    p = []
    for i in range(n):
        t, r = a0 + 2 * PI * (i + d.r.uniform(-0.25, 0.25)) / n, d.of(0.2, 0.5)
        p.append((d.sig(r * math.cos(t)), d.sig(r * math.sin(t))))
    v = shoelace(p)[0] * h
    xs, ys = zip(*p)
    return sketch([poly(p)]) + [cmd("solid.extrude", distance=h, **B)], v, bounds(min(xs), min(ys), 0, max(xs), max(ys), h), v, 1


@family("L and T outlines as rectangles times the height")
def extrude_profile(d):
    a, b, h = d.block()
    t = d.of(0.05, 0.3, min(a, b))
    if d.pick(True, False):
        p, area = [(0, 0), (a, 0), (a, t), (t, t), (t, b), (0, b)], a * t + (b - t) * t
    else:
        m = d.sig((a - t) / 2)
        p, area = [(0, 0), (a, 0), (a, t), (m + t, t), (m + t, b), (m, b), (m, t), (0, t)], a * t + (b - t) * t
    return sketch([poly(p)]) + [cmd("solid.extrude", distance=h, **B)], area * h, bounds(0, 0, 0, a, b, h), area * h, 1


@family("half a disc: pi r^2 / 2 times the height")
def extrude_half_disc(d):
    r, h = d.of(0.1, 0.5), d.of(0.05, 0.8)
    s = [cmd("sketch.line", points=[[-r, 0], [r, 0]], infer=False), cmd("sketch.arc.center_point", center=[0, 0], start=[r, 0], sweep=180)]
    v = PI * r * r / 2 * h
    return sketch(s) + [cmd("solid.extrude", distance=h, **B)], v, bounds(-r, 0, 0, r, r, h), v, 1


@family("the integral over the height of (a + 2 s z)(b + 2 s z), s the tangent of the taper")
def extrude_taper(d):
    a, b, h = d.block()
    deg = d.sig(d.r.uniform(1, 25)) * d.pick(-1, 1)
    s = math.tan(math.radians(deg))
    if min(a, b) + 2 * s * h < 0.1 * min(a, b):
        deg = -deg
        s = -s
    v = a * b * h + (a + b) * s * h**2 + 4 * s * s * h**3 / 3
    g = max(0, s * h)
    return (sketch([rect(0, 0, a, b)]) + [cmd("solid.extrude", distance=h, taper=f"{deg} deg", **B)], v,
            bounds(-g, -g, 0, a + g, b + g, h), abs(v - a * b * h), 1)


@family("box less a rectangular pocket cut from its top, or plus a pad on it")
def extrude_onto_box(d):
    a, b, c = d.block()
    x0, y0, x1, y1 = d.of(0.05, 0.4, a), d.of(0.05, 0.4, b), d.of(0.5, 0.95, a), d.of(0.5, 0.95, b)
    area, cut = (x1 - x0) * (y1 - y0), d.pick(True, False)
    h = d.of(0.1, 0.9, c)
    k = {"direction": "negative", **CUT} if cut else JOIN
    f = area * h
    return ([box(a, b, c, **B)] + sketch([rect(x0, y0, x1, y1)], offset=c) + [cmd("solid.extrude", sketch="S", distance=h, **k)],
            a * b * c + (-f if cut else f), bounds(0, 0, 0, a, b, c if cut else c + h), f, 1)


@family("Pappus: the outline's area times the way of its centroid")
def revolve_polygon(d):
    r0, w, h = d.of(0.05, 0.3), d.of(0.05, 0.4), d.of(0.1, 0.8)
    p = [(r0, 0), (d.sig(r0 + w), 0), (d.sig(r0 + w * d.r.uniform(0.5, 1)), h), (r0, d.sig(h * d.r.uniform(0.6, 1)))]
    a, cx = shoelace(p)
    deg = d.pick(360, 360, d.sig(d.r.uniform(20, 340)))
    v = a * cx * math.radians(deg)
    r = r0 + w
    size = bounds(-r, 0, -r, r, max(y for _, y in p), r) if deg == 360 else None
    return sketch([poly(p)]) + [cmd("solid.revolve", sketch="S", axis="y", angle=f"{deg} deg", **B)], v, size, v, 1


@family("Pappus: a stepped half outline on the axis, as cylinders")
def revolve_stepped(d):
    z, p, v, top = 0.0, [(0, 0)], 0.0, 0.0
    for _ in range(d.r.randint(2, 5)):
        r, h = d.of(0.05, 0.4), d.of(0.05, 0.3)
        p += [(r, z), (r, d.sig(z + h))]
        v += PI * r * r * (d.sig(z + h) - z)
        z, top = d.sig(z + h), max(top, r)
    p.append((0, z))
    return (sketch([poly(p)]) + [cmd("solid.revolve", sketch="S", axis="y", angle="360 deg", **B)], v,
            bounds(-top, 0, -top, top, z, top), v, 1)


@family("Pappus: a circle turned about an axis beside it")
def revolve_circle(d):
    r = d.of(0.02, 0.2)
    m, deg = d.sig(r * d.r.uniform(1.1, 5)), d.pick(360, d.sig(d.r.uniform(20, 340)))
    v = PI * r * r * m * math.radians(deg)
    return sketch([circle(m, 0, r)]) + [cmd("solid.revolve", sketch="S", axis="y", angle=f"{deg} deg", **B)], v, None, v, 1


@family("box less pi r^2 times the depth")
def hole_simple(d):
    a, b, c = d.block()
    m = min(a, b)
    dia = d.of(0.05, 0.6, m)
    x, y = d.of(0.35, 0.65, a), d.of(0.35, 0.65, b)
    deep = c if d.pick(True, False) else d.of(0.1, 0.9, c)
    k = {} if deep == c else {"depth": deep, "type": "simple"}
    f = PI * dia**2 / 4 * deep
    return [box(a, b, c, **B), cmd("solid.hole", position=[x, y, c], diameter=dia, **k)], a * b * c - f, bounds(0, 0, 0, a, b, c), f, 1


@family("box less the cylinder and the cone of a drill's tip")
def hole_drilled(d):
    a, b, c = d.block()
    dia = d.of(0.05, 0.4, min(a, b, c))
    deep, tip = d.of(0.1, 0.7, c), d.pick(90, 118, 135)
    f = PI * dia**2 / 4 * (deep + dia / 2 / math.tan(math.radians(tip / 2)) / 3)
    return ([box(a, b, c, **B), cmd("solid.hole", position=[d.sig(a / 2), d.sig(b / 2), c], diameter=dia, depth=deep, type="drilled", tip_angle=tip)],
            a * b * c - f, bounds(0, 0, 0, a, b, c), f, 1)


@family("box less two cylinders")
def hole_counterbore(d):
    a, b, c = d.block()
    wide = d.of(0.1, 0.6, min(a, b))
    dia, deep = d.of(0.3, 0.8, wide), d.of(0.1, 0.8, c)
    f = PI / 4 * (dia**2 * (c - deep) + wide**2 * deep)
    return ([box(a, b, c, **B), cmd("solid.hole", position=[d.sig(a / 2), d.sig(b / 2), c], diameter=dia, type="counterbore", cb_diameter=wide, cb_depth=deep)],
            a * b * c - f, bounds(0, 0, 0, a, b, c), f, 1)


@family("box less a cylinder and the cone over it")
def hole_countersink(d):
    a, b, c = d.block()
    wide = d.of(0.1, 0.6, min(a, b, c))
    dia, deg = d.of(0.4, 0.8, wide), d.pick(82, 90, 120)
    h = (wide - dia) / 2 / math.tan(math.radians(deg / 2))
    f = PI / 4 * dia**2 * (c - h) + PI * h / 12 * (wide**2 + wide * dia + dia**2)
    return ([box(a, b, c, **B), cmd("solid.hole", position=[d.sig(a / 2), d.sig(b / 2), c], diameter=dia, type="countersink", cs_diameter=wide, cs_angle=f"{deg} deg")],
            a * b * c - f, bounds(0, 0, 0, a, b, c), f, 1)


@family("a hole that breaks through a side: the disc less the segment outside, times the height")
def cut_hole_through_side(d):
    a, b, c = d.block()
    r = d.of(0.05, 0.3, min(a, b))
    x = d.sig(r * d.r.uniform(-0.9, 0.9))
    seg = r * r * math.acos(x / r) - x * math.sqrt(r * r - x * x)
    f = (PI * r * r - seg) * c
    return [box(a, b, c, **B), cyl(r, 3 * c, (x, d.sig(b / 2), -c), **CUT)], a * b * c - f, bounds(0, 0, 0, a, b, c), f, 1


@family("two boxes: their volumes, and the overlap as a box")
def combine_boxes(d):
    a, b, c = d.block()
    flush = d.pick(True, False)
    e, f, g = d.of(0.3, 0.9, a), d.of(0.3, 0.9, b), d.of(0.3, 0.9, c)
    x, y, z = d.sig(a - e / 2), 0 if flush else d.sig(-f / 3), 0 if flush else d.sig(c - g / 4)
    over = (a - x) * (min(b, y + f) - max(0, y)) * (min(c, z + g) - max(0, z))
    op = d.pick("join", "cut", "intersect")
    v = {"join": a * b * c + e * f * g - over, "cut": a * b * c - over, "intersect": over}[op]
    size = bounds(0, min(0, y), 0, x + e, max(b, y + f), max(c, z + g)) if op == "join" else bounds(0, 0, 0, a, b, c) if op == "cut" else None
    return [box(a, b, c, **B), box(e, f, g, (x, y, z), body_name="T"), cmd("solid.combine", target="B", tools=["T"], operation=op)], v, size, min(over, v), 1


@family("two cylinders crossing square: 8 times the integral of sqrt(a^2 - x^2) sqrt(b^2 - x^2), by Simpson")
def combine_crossing_cylinders(d):
    b = d.of(0.05, 0.3)
    a = b if d.pick(True, False, False) else d.of(0.2, 0.98, b)
    la, lb = d.sig(2 * b * d.r.uniform(1.2, 3)), d.sig(2 * b * d.r.uniform(1.2, 3))
    over = 8 * simpson(lambda t: (a * math.cos(t)) ** 2 * math.sqrt(max(0, b * b - (a * math.sin(t)) ** 2)), 0, PI / 2)
    op = d.pick("join", "cut", "intersect")
    va, vb = PI * a * a * la, PI * b * b * lb
    v = {"join": va + vb - over, "cut": vb - over, "intersect": over}[op]
    size = bounds(-la / 2, -b, -lb / 2, la / 2, b, lb / 2) if op == "join" else None
    n = 2 if op == "cut" and a == b else 1
    return ([cyl(b, lb, (0, 0, -lb / 2), **B), cyl(a, la, (-la / 2, 0, 0), "X", body_name="T"), cmd("solid.combine", target="B", tools=["T"], operation=op)],
            v, size, over, None if n == 2 else 1)


@family("a ball with a hole through its centre: 4/3 pi (R^2 - r^2)^1.5")
def cut_ball_bored(d):
    s = d.of(0.1, 0.5)
    r = d.of(0.1, 0.9, s)
    v = 4 / 3 * PI * (s * s - r * r) ** 1.5
    h = math.sqrt(s * s - r * r)
    return [cmd("solid.sphere", radius=s, center=[0, 0, 0], **B), cyl(r, 4 * s, (0, 0, -2 * s), **CUT)], v, bounds(-s, -s, -h, s, s, h), v, 1


@family("a ball cut flat: the ball less its cap pi h^2 (3R - h) / 3")
def cut_ball_flat(d):
    s = d.of(0.1, 0.5)
    z = d.sig(s * d.r.uniform(-0.8, 0.9))
    h = s - z
    cap = PI * h * h * (3 * s - h) / 3
    v = 4 / 3 * PI * s**3 - cap
    return ([cmd("solid.sphere", radius=s, center=[0, 0, 0], **B), box(4 * s, 4 * s, 4 * s, (-2 * s, -2 * s, z), **CUT)], v,
            None if z < 0 else bounds(-s, -s, -s, s, s, z), min(cap, v), 1)


@family("two balls that overlap: both less the lens")
def join_balls(d):
    a, b = d.of(0.1, 0.3), d.of(0.1, 0.3)
    e = d.sig(abs(a - b) + (a + b - abs(a - b)) * d.r.uniform(0.2, 0.9))
    lens = PI * (a + b - e) ** 2 * (e * e + 2 * e * (a + b) - 3 * (a - b) ** 2) / (12 * e)
    v = 4 / 3 * PI * (a**3 + b**3) - lens
    m = max(a, b)
    return ([cmd("solid.sphere", radius=a, center=[0, 0, 0], **B), cmd("solid.sphere", radius=b, center=[e, 0, 0], **JOIN)], v,
            bounds(min(-a, e - b), -m, -m, max(a, e + b), m, m), lens, 1)


@family("a cylinder with a cone on it, bored through: pi h / 3 (R^2 + R r + r^2)")
def join_cone_on_cylinder(d):
    r, h, k = d.of(0.1, 0.4), d.of(0.1, 0.5), d.of(0.1, 0.5)
    t = d.of(0.3, 0.9, r)
    bore = d.of(0.2, 0.8, t)
    v = PI * r * r * h + PI * k / 3 * (r * r + r * t + t * t) - PI * bore**2 * (h + k)
    return ([cyl(r, h, **B), cmd("solid.cone", radius=r, top_radius=t, height=k, base=[0, 0, h], **JOIN), cyl(bore, 3 * (h + k), (0, 0, -h - k), **CUT)],
            v, bounds(-r, -r, 0, r, r, h + k), PI * bore**2 * (h + k), 1)


@family("half a ring: pi^2 R r^2")
def cut_torus_half(d):
    m = d.of(0.1, 0.4)
    r = d.of(0.1, 0.8, m)
    v = PI * PI * m * r * r
    s = m + r
    return ([cmd("solid.torus", major=m, minor=r, **B), box(4 * s, 4 * s, 4 * s, (-2 * s, 0, -2 * s), **CUT)], v, bounds(-s, -s, -r, s, 0, r), v, 1)


def _edges_of_box(d, kind, share):
    a, b, c = d.block()
    return a, b, c, d.of(0.02, share, min(a, b, c))


def _one_edge(d, kind):
    a, b, c, r = _edges_of_box(d, kind, 0.8)
    f = (Q if kind == "fillet" else 0.5) * r * r * c
    return [box(a, b, c, **B), edge(kind, [(0, 0, c / 2)], r)], a * b * c - f, bounds(0, 0, 0, a, b, c), f, 1


def _four_edges(d, kind):
    a, b, c, r = _edges_of_box(d, kind, 0.45)
    f = 4 * (Q if kind == "fillet" else 0.5) * r * r * c
    return [box(a, b, c, **B), edge(kind, [(x, y, c / 2) for x in (0, a) for y in (0, b)], r)], a * b * c - f, bounds(0, 0, 0, a, b, c), f, 1


def _top_loop(d, kind):
    a, b, c, r = _edges_of_box(d, kind, 0.45)
    f = blend(kind, r, 2 * (a + b), 4)
    return ([box(a, b, c, **B), edge(kind, [(a / 2, 0, c), (a / 2, b, c), (0, b / 2, c), (a, b / 2, c)], r)], a * b * c - f,
            bounds(0, 0, 0, a, b, c), f, 1)


def _rounded_plate(d, kind):
    a, b, c = d.block()
    k = d.of(0.1, 0.45, min(a, b))
    r = d.of(0.05, 0.9, min(k, c))
    f = blend(kind, r, 2 * (a + b) - 8 * k + 2 * PI * k, PI)
    return ([box(a, b, c, **B), edge("fillet", [(x, y, c / 2) for x in (0, a) for y in (0, b)], k), edge(kind, [(a / 2, 0, c)], r, tangent_chain=True)],
            (a * b - 4 * Q * k * k) * c - f, bounds(0, 0, 0, a, b, c), f, 1)


def _cylinder_rim(d, kind):
    s, h = d.of(0.1, 0.5), d.of(0.1, 0.8)
    r = d.of(0.02, 0.8, min(s, h))
    f = blend(kind, r, 2 * PI * s, PI)
    return [cyl(s, h, **B), edge(kind, [rim(s, h, d.r.uniform(0, 6))], r)], PI * s * s * h - f, bounds(-s, -s, 0, s, s, h), f, 1


def _hole_rim(d, kind):
    a, b, c = d.block()
    s = d.of(0.1, 0.3, min(a, b))
    r = d.of(0.05, 0.9, min(c, min(a, b) / 2 - s))
    f = blend(kind, r, 2 * PI * s, -PI)
    x, y, z = rim(s, c, d.r.uniform(0, 6))
    return ([box(a, b, c, **B), cyl(s, 3 * c, (a / 2, b / 2, -c), **CUT), edge(kind, [(a / 2 + x, b / 2 + y, z)], r)],
            (a * b - PI * s * s) * c - f, bounds(0, 0, 0, a, b, c), f, 1)


def _boss_foot(d, kind):
    a, b, c = d.block()
    s, h = d.of(0.1, 0.3, min(a, b)), d.of(0.2, 0.8, c)
    r = d.of(0.05, 0.9, min(h, min(a, b) / 2 - s))
    f = blend(kind, r, 2 * PI * s, -PI)
    x, y, z = rim(s, c, d.r.uniform(0, 6))
    return ([box(a, b, c, **B), cyl(s, h, (a / 2, b / 2, c), **JOIN), edge(kind, [(a / 2 + x, b / 2 + y, z)], r)],
            a * b * c + PI * s * s * h + f, bounds(0, 0, 0, a, b, c + h), f, 1)


def _inner_corner(d, kind):
    a, b, h = d.block()
    t = d.of(0.1, 0.4, min(a, h))
    r = d.of(0.05, 0.9, min(a, h) - t)
    f = (Q if kind == "fillet" else 0.5) * r * r * b
    return ([box(a, b, t, **B), box(t, b, h, **JOIN), edge(kind, [(t, b / 2, t)], r)], a * b * t + (h - t) * b * t + f, bounds(0, 0, 0, a, b, h), f, 1)


def _pocket_corners(d, kind):
    a, b, c = d.block()
    w = d.of(0.05, 0.25, min(a, b))
    h, p, q = d.of(0.2, 0.9, c), a - 2 * w, b - 2 * w
    r = d.of(0.05, 0.45, min(p, q))
    f = 4 * (Q if kind == "fillet" else 0.5) * r * r * h
    e = [(x, y, c - h / 2) for x in (w, a - w) for y in (w, b - w)]
    return [box(a, b, c, **B), box(p, q, 2 * h, (w, w, c - h), **CUT), edge(kind, e, r)], a * b * c - p * q * h + f, bounds(0, 0, 0, a, b, c), f, 1


BLENDS = [
    (_one_edge, "box less the strip along one edge"),
    (_four_edges, "box less the strips along its four upright edges"),
    (_top_loop, "box with its four top edges done, the corners mitred: the inset integrated over the depth"),
    (_rounded_plate, "plate with round corners, its whole top edge done: the inset integrated over the depth"),
    (_cylinder_rim, "cylinder less its rim, by layers"),
    (_hole_rim, "plate with a hole, less the hole's rim, by layers"),
    (_boss_foot, "post on a plate plus the filled foot, by layers"),
    (_inner_corner, "angle plus the strip in its inner corner"),
    (_pocket_corners, "box less a pocket plus the strips in the pocket's four corners"),
]
for _f, _m in BLENDS:
    for _kind in ("fillet", "chamfer"):
        FAMILIES[_kind + _f.__name__] = ((lambda d, f=_f, k=_kind: f(d, k)), _m)


@family("box with all twelve edges round: the inner box, its six slabs, twelve quarter rods and one ball")
def fillet_all_edges(d):
    a, b, c, r = _edges_of_box(d, "fillet", 0.45)
    p, q, s = a - 2 * r, b - 2 * r, c - 2 * r
    v = p * q * s + 2 * r * (p * q + q * s + p * s) + PI * r * r * (p + q + s) + 4 / 3 * PI * r**3
    e = [(x, y, c / 2) for x in (0, a) for y in (0, b)] + [(x, b / 2, z) for x in (0, a) for z in (0, c)] + [(a / 2, y, z) for y in (0, b) for z in (0, c)]
    return [box(a, b, c, **B), edge("fillet", e, r)], v, bounds(0, 0, 0, a, b, c), a * b * c - v, 1


@family("three edges round at one corner: their strips, and a cube less an eighth of a ball")
def fillet_corner(d):
    a, b, c, r = _edges_of_box(d, "fillet", 0.8)
    f = Q * r * r * (a + b + c - 3 * r) + r**3 * (1 - PI / 6)
    return [box(a, b, c, **B), edge("fillet", [(a / 2, 0, c), (0, b / 2, c), (0, 0, c / 2)], r)], a * b * c - f, bounds(0, 0, 0, a, b, c), f, 1


@family("chamfer with two distances: half their product times the edge")
def chamfer_two_distances(d):
    a, b, c, r = _edges_of_box(d, "chamfer", 0.8)
    s = d.of(0.02, 0.8, min(a, b, c))
    return ([box(a, b, c, **B), cmd("solid.chamfer", edges=[[0, 0, c / 2]], distance=r, distance2=s, body="B")], a * b * c - r * s * c / 2,
            bounds(0, 0, 0, a, b, c), r * s * c / 2, 1)


@family("box less the box inside its walls, open at the top or closed")
def shell_box(d):
    a, b, c = d.block()
    t, open_ = d.of(0.01, 0.35, min(a, b, c)), d.pick(True, True, False)
    f = (a - 2 * t) * (b - 2 * t) * (c - t if open_ else c - 2 * t)
    return ([box(a, b, c, **B), cmd("solid.shell", faces=[[a / 2, b / 2, c]] if open_ else [], thickness=t, body="B")], a * b * c - f,
            bounds(0, 0, 0, a, b, c), min(f, a * b * c - f), 1, 1 if open_ else 2)


@family("cylinder less the cylinder inside its wall")
def shell_cylinder(d):
    s, h = d.of(0.1, 0.5), d.of(0.1, 0.9)
    t, both = d.of(0.01, 0.4, min(s, h)), d.pick(True, False)
    v = PI * s * s * h - PI * (s - t) ** 2 * (h if both else h - t)
    return ([cyl(s, h, **B), cmd("solid.shell", faces=[[0, 0, h]] + ([[0, 0, 0]] if both else []), thickness=t, body="B")], v,
            bounds(-s, -s, 0, s, s, h), v, 1)


@family("cone frustum less the frustum inside: the wall moved in by t / cos of the half angle")
def shell_cone(d):
    s, h = d.of(0.15, 0.5), d.of(0.2, 0.8)
    e = d.of(0.4, 0.9, s)
    t, g = d.of(0.01, 0.25, min(e, h)), (s - e) / h
    c = math.sqrt(1 + g * g)
    p, q = s - t * g - t * c, e - t * c
    v = PI * h / 3 * (s * s + s * e + e * e) - PI * (h - t) / 3 * (p * p + p * q + q * q)
    return ([cmd("solid.cone", radius=s, top_radius=e, height=h, base=[0, 0, 0], **B), cmd("solid.shell", faces=[[0, 0, h]], thickness=t, body="B")], v,
            bounds(-s, -s, 0, s, s, h), v, 1)


def tub(a, b, h, k):
    """A tub a x b x h with its upright edges and the ones round its floor rounded by k."""
    return (a * b - 4 * Q * k * k) * h - blend("fillet", k, 2 * (a + b) - 8 * k + 2 * PI * k, PI)


@family("tub with round corners and floor, less the same tub smaller by its wall")
def shell_tub(d):
    a, b, h = d.block()
    k = d.of(0.1, 0.45, min(a, b, h))
    t = d.of(0.1, 0.8, k)
    v = tub(a, b, h, k) - tub(a - 2 * t, b - 2 * t, h - t, k - t)
    return ([box(a, b, h, **B), edge("fillet", [(x, y, h / 2) for x in (0, a) for y in (0, b)], k), edge("fillet", [(a / 2, 0, 0)], k, tangent_chain=True),
             cmd("solid.shell", faces=[[a / 2, b / 2, h]], thickness=t, body="B")], v, bounds(0, 0, 0, a, b, h), v, 1)


@family("box less the wedge one drafted side takes")
def draft_one_side(d):
    a, b, c = d.block()
    deg = d.sig(math.degrees(math.atan(d.r.uniform(0.02, 0.7) * min(a / c, 1))))
    f = c * c * math.tan(math.radians(deg)) / 2 * b
    return ([box(a, b, c, **B), cmd("solid.draft", faces=[[a, b / 2, c / 2]], angle=f"{deg} deg", neutral="XY")], a * b * c - f,
            bounds(0, 0, 0, a, b, c), f, 1)


@family("all four sides drafted: the integral of (a - 2 s z)(b - 2 s z)")
def draft_four_sides(d):
    a, b, c = d.block()
    deg = d.sig(math.degrees(math.atan(d.r.uniform(0.02, 0.4) * min(min(a, b) / c, 1))))
    s = math.tan(math.radians(deg))
    f = (a + b) * s * c * c - 4 * s * s * c**3 / 3
    return ([box(a, b, c, **B), cmd("solid.draft", faces=[[a, b / 2, c / 2], [0, b / 2, c / 2], [a / 2, 0, c / 2], [a / 2, b, c / 2]], angle=f"{deg} deg", neutral="XY")],
            a * b * c - f, bounds(0, 0, 0, a, b, c), f, 1)


@family("cut in two by a plane: two bodies, together as large as before")
def split_by_plane(d):
    kind = d.pick("box", "cylinder", "ball", "ring", "cone")
    s, h = d.of(0.1, 0.5), d.of(0.1, 0.8)
    first, v, mid = {
        "box": (box(s, s, h, **B), s * s * h, [s / 2, s / 2, h / 2]),
        "cylinder": (cyl(s, h, **B), PI * s * s * h, [0, 0, h / 2]),
        "ball": (cmd("solid.sphere", radius=s, center=[0, 0, 0], **B), 4 / 3 * PI * s**3, [0, 0, 0]),
        "ring": (cmd("solid.torus", major=s, minor=d.sig(s / 3), **B), 2 * PI * PI * s * d.sig(s / 3) ** 2, [0, 0, 0]),
        "cone": (cmd("solid.cone", radius=s, top_radius=d.sig(s / 2), height=h, base=[0, 0, 0], **B), PI * h / 3 * (s * s + s * d.sig(s / 2) + d.sig(s / 2) ** 2), [0, 0, h / 2]),
    }[kind]
    n = [0, 0, 1] if kind == "ring" else [d.sig(d.r.uniform(-1, 1)), d.sig(d.r.uniform(-1, 1)), d.sig(d.r.uniform(0.2, 1))]
    return [first, cmd("solid.split_body", body="B", plane={"origin": mid, "normal": n})], v, None, v, 2


@family("box with one side moved, a hole beside it")
def press_pull_flat(d):
    a, b, c = d.block()
    m, r = d.sig(a * d.r.uniform(0.05, 0.4) * d.pick(-1, 1)), d.of(0.05, 0.2, min(a, b))
    return ([box(a, b, c, **B), cyl(r, 3 * c, (a / 4, b / 2, -c), **CUT), cmd("solid.press_pull", face=[a, b / 2, c / 2], distance=m)],
            (a + m) * b * c - PI * r * r * c, bounds(0, 0, 0, a + m, b, c), abs(m) * b * c, 1)


@family("cylinder with its side moved")
def press_pull_round(d):
    s, h = d.of(0.1, 0.4), d.of(0.1, 0.8)
    m = d.sig(s * d.r.uniform(0.05, 0.5) * d.pick(-1, 1))
    k = s + m
    return ([cyl(s, h, **B), cmd("solid.press_pull", face=rim(s, h / 2, 1.0), distance=m)], PI * k * k * h, bounds(-k, -k, 0, k, k, h),
            PI * abs(k * k - s * s) * h, 1)


@family("plate less a grid of holes")
def pattern_grid(d):
    n, m, p = d.r.randint(2, 6), d.r.randint(2, 6), d.of(0.05, 0.15)
    r, c = d.of(0.1, 0.45, p), d.of(0.02, 0.3)
    a, b = d.sig(p * n), d.sig(p * m)
    f = n * m * PI * r * r * c
    return ([box(a, b, c, **B), cyl(r, 3 * c, (d.sig(p / 2), d.sig(p / 2), -c), name="H", **CUT),
             cmd("solid.pattern.rectangular", features=["H"], dir1=[1, 0, 0], count1=n, spacing1=p, dir2=[0, 1, 0], count2=m, spacing2=p)],
            a * b * c - f, bounds(0, 0, 0, a, b, c), f, 1)


@family("disc less a ring of holes, or plus a ring of posts")
def pattern_ring(d):
    s, c, n = d.of(0.2, 0.5), d.of(0.02, 0.3), d.r.randint(3, 16)
    e = d.of(0.5, 0.75, s)
    r = d.of(0.2, 0.85, min(e * math.sin(PI / n), s - e))
    cut, h = d.pick(True, False), d.of(0.02, 0.3)
    f = n * PI * r * r * (c if cut else h)
    one = cyl(r, 3 * c, (e, 0, -c), name="H", **CUT) if cut else cyl(r, h, (e, 0, c), name="H", **JOIN)
    return ([cyl(s, c, **B), one, cmd("solid.pattern.circular", features=["H"], axis="Z", count=n, angle="360 deg")],
            PI * s * s * c + (-f if cut else f), bounds(-s, -s, 0, s, s, c if cut else c + h), f, 1)


@family("a part and its mirror image, joined at the plane or apart")
def mirror_body(d):
    a, b, c = d.block()
    s, h, gap = d.of(0.1, 0.45, min(a, b)), d.of(0.1, 0.5, c), d.pick(0, d.of(0.05, 0.3))
    v = a * b * c + PI * s * s * h
    k = {"combine": True} if gap == 0 else {}
    return ([box(a, b, c, (gap, 0, 0), **B), cyl(s, h, (gap + a / 2, b / 2, c), **JOIN), cmd("solid.mirror", bodies=["B"], plane="YZ", **k)],
            2 * v, bounds(-gap - a, 0, 0, gap + a, b, c + h), v, 1 if gap == 0 else 2)


@family("Pappus: the section's area times the length of a path of line, arc and line")
def sweep_bent(d):
    w, up, on = d.of(0.01, 0.06), d.of(0.1, 0.5), d.of(0.1, 0.5)
    t = d.sig(w * d.r.uniform(2, 6))
    q, u = t * math.sin(PI / 4), t * (1 - math.cos(PI / 4))
    path = [cmd("sketch.line", points=[[0, 0], [0, up]], ids=["l1"], infer=False),
            cmd("sketch.arc.three_point", start=[0, up], through=[u, up + q], end=[t, up + t], id="a1"),
            cmd("sketch.line", points=[[t, up + t], [t + on, up + t]], ids=["l2"], infer=False)]
    round_ = d.pick(True, False)
    v = (PI * w * w if round_ else 4 * w * w) * (up + on + PI / 2 * t)
    return (sketch([circle(0, 0, w) if round_ else rect(-w, -w, w, w)], "S") + sketch(path, "P", "XZ")
            + [cmd("solid.sweep", sketch="S", path_sketch="P", path=["l1", "a1", "l2"], **B)], v, None, v, 1)


@family("prismatoid between two rectangles, or a frustum between two circles")
def loft_two_sections(d):
    a, b, e, f, h = d.of(0.1, 0.6), d.of(0.1, 0.6), d.of(0.1, 0.6), d.of(0.1, 0.6), d.of(0.1, 0.8)
    if d.pick(True, False):
        lo, hi = rect(-a / 2, -b / 2, a / 2, b / 2), rect(-e / 2, -f / 2, e / 2, f / 2)
        v, x, y = h / 6 * (a * b + (a + e) * (b + f) + e * f), max(a, e) / 2, max(b, f) / 2
    else:
        lo, hi, v = circle(0, 0, a / 2), circle(0, 0, e / 2), PI * h / 12 * (a * a + a * e + e * e)
        x = y = max(a, e) / 2
    return (sketch([lo], "A") + sketch([hi], "Z", offset=h) + [cmd("solid.loft", sections=[{"sketch": "A"}, {"sketch": "Z"}], operation="new", **B)],
            v, bounds(-x, -y, 0, x, y, h), v, 1)


@family("angle bracket: two plates, the round in the corner, two holes")
def part_bracket(d):
    a, b, h = d.of(0.5, 1), d.of(0.3, 0.7), d.of(0.3, 0.8)
    t = d.of(0.08, 0.2, min(a, b, h))
    r = d.of(0.1, 0.25, min(a, h))
    s = d.of(0.03, 0.12, min(a, b))
    x = d.sig(0.7 * a)
    v = a * b * t + (h - t) * b * t + Q * r * r * b - 2 * PI * s * s * t
    return ([box(a, b, t, **B), box(t, b, h, **JOIN), edge("fillet", [(t, b / 2, t)], r)]
            + [cmd("solid.hole", position=[x, d.sig(y * b), t], diameter=2 * s) for y in (0.25, 0.75)],
            v, bounds(0, 0, 0, a, b, h), 2 * PI * s * s * t, 1)


@family("flange: disc, hub with a round foot, bore, ring of bolt holes, chamfered rim")
def part_flange(d):
    s = d.of(0.25, 0.5)
    c, hub, h, n = d.of(0.1, 0.3, s), d.of(0.3, 0.45, s), d.of(0.3, 0.8, s), d.r.randint(3, 8)
    bore, foot, bolt, e, k = d.of(0.4, 0.8, hub), d.of(0.05, 0.12, s), d.of(0.03, 0.08, s), d.sig(0.78 * s), d.of(0.05, 0.4, min(c, 0.1 * s))
    v = PI * s * s * c + PI * hub**2 * h - PI * bore**2 * (c + h) + blend("fillet", foot, 2 * PI * hub, -PI) - n * PI * bolt**2 * c - blend("chamfer", k, 2 * PI * s, PI)
    return ([cyl(s, c, **B), cyl(hub, h, (0, 0, c), **JOIN), cyl(bore, 3 * (c + h), (0, 0, -c - h), **CUT), edge("fillet", [rim(hub, c, 0.7)], foot),
             cyl(bolt, 3 * c, (e, 0, -c), name="H", **CUT), cmd("solid.pattern.circular", features=["H"], axis="Z", count=n, angle="360 deg"),
             edge("chamfer", [rim(s, c, 0.4)], k)], v, bounds(-s, -s, 0, s, s, c + h), blend("chamfer", k, 2 * PI * s, PI), 1)


@family("enclosure: box with round corners, shelled, four posts inside, each with a blind hole")
def part_enclosure(d):
    a, b, h = d.of(0.6, 1), d.of(0.4, 0.8), d.of(0.2, 0.5)
    m = min(a, b, h)
    k, t = d.of(0.1, 0.2, m), d.of(0.02, 0.08, m)
    post, up = d.of(0.05, 0.09, m), d.of(0.3, 0.7, h - t)
    hole, deep = d.of(0.3, 0.7, post), d.of(0.3, 0.9, up)
    x, y, i = d.sig(0.25 * a), d.sig(0.25 * b), k - t
    v = (a * b - 4 * Q * k * k) * h - ((a - 2 * t) * (b - 2 * t) - 4 * Q * i * i) * (h - t) + 4 * PI * (post**2 * up - hole**2 * deep)
    at = [(p, q) for p in (x, a - x) for q in (y, b - y)]
    return ([box(a, b, h, **B), edge("fillet", [(p, q, h / 2) for p in (0, a) for q in (0, b)], k), cmd("solid.shell", faces=[[a / 2, b / 2, h]], thickness=t, body="B")]
            + [cyl(post, up, (p, q, t), **JOIN) for p, q in at]
            + [cmd("solid.hole", position=[p, q, t + up], diameter=2 * hole, depth=deep, type="simple") for p, q in at],
            v, bounds(0, 0, 0, a, b, h), 4 * PI * hole**2 * deep, 1)


@family("shaft of three steps with a keyway and chamfered ends")
def part_shaft(d):
    r = [d.of(0.03, 0.06), 0, 0]
    r[1], r[2] = d.sig(r[0] * d.r.uniform(1.15, 1.8)), d.sig(r[0] * d.r.uniform(0.7, 1.1))
    if r[2] == r[0]:
        r[2] = d.sig(r[0] * 0.8)
    l = [d.of(0.15, 0.35) for _ in range(3)]
    z = [0, l[0], l[0] + l[1], sum(l)]
    k, w = d.of(0.05, 0.2, min(r)), d.of(0.4, 0.6, r[1])
    deep = d.of(0.3, 0.5, w)
    s, n = r[1], d.of(0.3, 0.8, l[1])
    # The keyway's section: the strip |y| < w / 2 of the circle beyond x = s - deep.
    key = (w / 2 * math.sqrt(s * s - w * w / 4) + s * s * math.asin(w / 2 / s) - w * (s - deep)) * n
    v = sum(PI * p * p * q for p, q in zip(r, l)) - key - blend("chamfer", k, 2 * PI * r[0], PI) - blend("chamfer", k, 2 * PI * r[2], PI)
    m = max(r)
    return ([cyl(r[0], l[0], **B), cyl(r[1], l[1], (0, 0, z[1]), **JOIN), cyl(r[2], l[2], (0, 0, z[2]), **JOIN),
             box(2 * s, w, n, (s - deep, -w / 2, z[1] + (l[1] - n) / 2), **CUT), edge("chamfer", [rim(r[0], 0, 0.9), rim(r[2], z[3], 0.9)], k)],
            v, bounds(-m, -m, 0, m, m, z[3]), min(key, blend("chamfer", k, 2 * PI * r[2], PI)), 1)


def write(out, per_family):
    count = 0
    for name in sorted(FAMILIES):
        make, method = FAMILIES[name]
        for i in range(per_family):
            commands, volume, size, feature, bodies, *shells = make(Draw(f"{name}:{i}"))
            slack = max(1e-3 * abs(feature), 1e-6 * volume)
            want = {"sources": ["tangency-labs/solidcraft#42580"], "what": f"{name.replace('_', ' ')}, part {i}", "source": "analytic", "method": method,
                    "volume_mm3": [volume - slack, volume + slack], "worked_out_mm3": volume}
            if bodies is not None:
                want["body_count"] = bodies
            if shells:
                want["shells"] = shells[0]
            if size:
                want["bbox"] = size
            folder = Path(out) / name / f"{i:03d}"
            folder.mkdir(parents=True, exist_ok=True)
            (folder / "recipe.json").write_text(json.dumps({"commands": commands}))
            (folder / "expected.json").write_text(json.dumps(want))
            count += 1
    return count


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("out")
    p.add_argument("--per-family", type=int, default=35)
    a = p.parse_args()
    print(f"{write(a.out, a.per_family)} parts of {len(FAMILIES)} families in {a.out}")
