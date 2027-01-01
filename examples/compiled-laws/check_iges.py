"""Audit SolidCraft's untrimmed quadrilateral IGES export, without healing."""
import json
import math
from reference import reference
from collections import defaultdict
from pathlib import Path
import sys


def require(condition, detail):
    if not condition:
        raise ValueError(detail)


def basis(t):
    s = 1-t
    return ((s**3, 3*t*s*s, 3*t*t*s, t**3),
            (-3*s*s, 3*s*s-6*t*s, 6*t*s-3*t*t, 3*t*t))


# Position dotted with the cross product of the partials has degree at most
# eight per variable on a nonrational bicubic. Five Gauss nodes integrate
# through degree nine in exact arithmetic.
QUAD = [(basis((1+x)/2), w/2) for x, w in (
    (-0.906179845938664, 0.236926885056189),
    (-0.538469310105683, 0.478628670499366),
    (0., 0.568888888888889),
    (0.538469310105683, 0.478628670499366),
    (0.906179845938664, 0.236926885056189),
)]


def insert(knots, points):
    """Insert one copy of each double interior knot to isolate Bezier spans."""
    require(knots[:4] == [0.]*4 and knots[-4:] == [1.]*4, "unclamped axis")
    require(len(knots) == len(points)+4 and len(points) % 2 == 0, "axis length")
    out = list(points[:2])
    for i in range(2, len(points)-2, 2):
        a, b, c, d = knots[i+1:i+5]
        require(a < b == c < d, "expected double interior knots")
        t = (b-a)/(d-a)
        p, q = points[i:i+2]
        out.extend([p, tuple(x + t*(y-x) for x, y in zip(p, q)), q])
    out.extend(points[-2:])
    return out


def net(row, surfaces=None):
    nu, nv = int(row[0])+1, int(row[1])+1
    require(row[2:4] == [b"3", b"3"] and min(nu, nv) >= 4, "expected bicubic")
    offset = 9 + nu + nv + 8
    require(len(row) == offset + 4*nu*nv + 4, "control count")
    ku = list(map(float, row[9:13+nu]))
    kv = list(map(float, row[13+nu:offset]))
    require(all(float(x) == 1 for x in row[offset:offset+nu*nv]), "unsupported weight")
    require(list(map(float, row[-4:])) == [0., 1., 0., 1.], "partial surface")
    xyz = iter(map(float, row[offset+nu*nv:-4]))
    grid = [[(next(xyz), next(xyz), next(xyz)) for _ in range(nu)] for _ in range(nv)]
    if surfaces is not None:
        surfaces.append((ku, kv, list(zip(*grid))))
    rows = [insert(ku, row) for row in grid]
    return [insert(kv, col) for col in zip(*rows)]


def cells(cols):
    for i in range(0, len(cols)-1, 3):
        for j in range(0, len(cols[0])-1, 3):
            yield [cols[x][y] for y in range(j, j+4) for x in range(i, i+4)]


def edge_controls(row):
    n = int(row[0])+1
    require(int(row[1]) == 3 and len(row) == 15+5*n, "expected cubic curve")
    knots = list(map(float, row[6:10+n]))
    require(all(float(x) == 1 for x in row[10+n:10+2*n]), "edge weights")
    xyz = iter(map(float, row[10+2*n:-5]))
    return insert(knots, list(zip(xyz, xyz, xyz)))


def cross(a, b):
    x, y, z = a
    i, j, k = b
    return (y*k-z*j, z*i-x*k, x*j-y*i)


def normals(border, inside, sense):
    def combine(weights, vectors):
        return tuple(sum(x*y for x, y in zip(weights, axis)) for axis in zip(*vectors))
    for i in range(0, len(border)-1, 3):
        row = border[i:i+4]
        delta = [tuple(a-b for a, b in zip(q, p))
                 for p, q in zip(row, inside[i:i+4])]
        for t in (0., 0.25, 0.5, 0.75, 1.):
            pos, der = basis(t)
            n = cross(combine(der, row), combine(pos, delta))
            scale = math.hypot(*n) * (1 if sense else -1)
            require(math.isfinite(scale) and scale != 0, "singular seam")
            yield tuple(x/scale for x in n)


def seam_samples(cols, curve, sense):
    # Match a topological edge only to a side of its own incident surface.
    rows = list(zip(*cols))
    sides = [(rows[0], rows[1]), (cols[-1], cols[-2]),
             (rows[-1][::-1], rows[-2][::-1]), (cols[0][::-1], cols[1][::-1])]
    for border, inside in sides:
        if len(border) != len(curve):
            continue
        for rev in (False, True):
            ordered = border[::-1] if rev else border
            if math.dist(ordered[0], curve[0]) > 1e-7:
                continue
            gap = max(math.dist(p, q) for p, q in zip(ordered, curve))
            if gap <= 1e-7:
                samples = list(normals(border, inside, sense))
                return gap, samples[::-1] if rev else samples
    raise ValueError("edge does not match a fitted boundary")


def flux(points):
    total = 0.
    for (u, du), wu in QUAD:
        for (v, dv), wv in QUAD:
            x = y = z = a = b = c = d = e = f = 0.
            for j in range(4):
                for i in range(4):
                    p, q, r = points[4*j+i]
                    h, s, t = u[i]*v[j], du[i]*v[j], u[i]*dv[j]
                    x += h*p
                    y += h*q
                    z += h*r
                    a += s*p
                    b += s*q
                    c += s*r
                    d += t*p
                    e += t*q
                    f += t*r
            total += wu*wv*(x*(b*f-c*e) + y*(c*d-a*f) + z*(a*e-b*d))
    return total/3


def audit(path, expected_chi, collect=None, surfaces=None):
    records = path.read_bytes().splitlines()
    require(all(len(r) == 80 for r in records), "bad record width")
    require(b"2HMM" in b"".join(r[:72] for r in records if r[72:73] == b"G"), "units")
    directory = {int(r[73:]): int(r[:8]) for r in records
                 if r[72:73] == b"D" and int(r[73:]) % 2}
    parts = defaultdict(list)
    for r in records:
        if r[72:73] == b"P":
            parts[int(r[64:72])].append(r[:64].strip())

    def fields(key, kind):
        require(directory[key] == kind, (key, kind))
        data = b"".join(parts[key])
        require(data.endswith(b";"), key)
        row = data[:-1].split(b",")
        require(int(row[0]) == kind, key)
        return row[1:]

    def only(kind):
        key, = (k for k, v in directory.items() if v == kind)
        return key

    solid = fields(only(186), 186)
    require(solid[1:3] == [b"1", b"0"], "outer shell or voids")
    shell = list(map(int, fields(int(solid[0]), 514)))
    require(len(shell) == 1 + 2*shell[0], "shell size")
    vertex_key = only(502)
    vertices = fields(vertex_key, 502)
    nv = int(vertices[0])
    require(len(vertices) == 1 + 3*nv, "vertex count")
    edge_key = only(504)
    edges = list(map(int, fields(edge_key, 504)))
    require(len(edges) == 1 + 5*edges[0], "edge count")
    uses = defaultdict(list)
    graph = defaultdict(set)
    faces = set()
    volumes = []
    pending = {}
    worst_gap = worst_angle = 0.
    for face, sense in zip(shell[1::2], shell[2::2]):
        require(face not in faces and sense in (0, 1), face)
        faces.add(face)
        surface, loops, outer, loop = map(int, fields(face, 510))
        require(directory[surface] == 128 and loops == outer == 1, face)
        cols = net(fields(surface, 128), surfaces)
        for cell in cells(cols):
            volumes.append((1 if sense else -1)*flux(cell))
            if collect is not None:
                collect(cell, sense)
        boundary = list(map(int, fields(loop, 508)))
        require(boundary[0] == 4 and len(boundary) == 21, loop)
        chain = []
        for j in range(1, 21, 5):
            typ, key, index, along, curves = boundary[j:j+5]
            require(typ == curves == 0 and key == edge_key and 1 <= index <= edges[0], loop)
            start = 1 + 5*(index-1)
            curve, va, a, vb, b = edges[start:start+5]
            require(directory[curve] == 126 and va == vb == vertex_key, index)
            require(1 <= a <= nv and 1 <= b <= nv and a != b and along in (0, 1), index)
            chain.append((a, b) if along else (b, a))
            uses[index].append((face, along == sense))
            gap, samples = seam_samples(cols, edge_controls(fields(curve, 126)), sense)
            worst_gap = max(worst_gap, gap)
            if index in pending:
                for v, w in zip(samples, pending.pop(index), strict=True):
                    angle = math.atan2(math.hypot(*cross(v, w)), sum(x*y for x, y in zip(v, w)))
                    worst_angle = max(worst_angle, math.degrees(angle))
            else:
                pending[index] = samples
        require(all(a[1] == b[0] for a, b in zip(chain, chain[1:] + chain[:1])), loop)
    require(len(uses) == edges[0], "unused edge")
    for edge, pair in uses.items():
        (a, forward), (b, reverse) = pair
        require(a != b and forward != reverse, edge)
        graph[a].add(b)
        graph[b].add(a)
    seen, stack = set(), [next(iter(faces))]
    while stack:
        f = stack.pop()
        if f not in seen:
            seen.add(f)
            stack.extend(graph[f])
    chi = nv - len(uses) + len(faces)
    require(seen == faces and chi == expected_chi, (len(seen), chi))
    volume = math.fsum(volumes)
    cases = json.loads(Path(__file__).with_name("cases.json").read_text())
    name = path.parent.name if path.stem == "model" else path.stem
    target = reference(name, cases[name])
    require(abs(volume/target-1) < 0.001, (volume, target))
    require(not pending and worst_angle <= 0.1, ("seam normal mismatch", worst_angle))
    return dict(file=name, volume_mm3=volume, reference_mm3=target, vertices=nv,
                max_edge_control_gap_mm=worst_gap, max_sampled_normal_deg=worst_angle,
                edges=len(uses), faces=len(faces), spans=len(volumes), euler=chi)


if __name__ == "__main__":
    for filename in sys.argv[1:]:
        path = Path(filename)
        name = path.parent.name if path.stem == "model" else path.stem
        print(json.dumps(audit(path, 0 if name.startswith("T") else 2)))
