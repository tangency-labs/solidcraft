"""Check injectivity of a closed oriented fixture mesh by radial projection.

Use after the link and manifold checks. On spheres project from the origin,
on tori from the nearest point on the major circle. A strictly positive
projected Jacobian on every closed triangle implies an orientation-preserving
local map in the face interiors and across edges. At each vertex the oriented
link winds a positive number of times. The map is therefore open even at
vertices. A single regular direction with one preimage gives degree one.
Two preimages anywhere would give two over nearby regular values as well.
This rules out self contacts and crossings for these particular fixtures.
"""
from decimal import Decimal
import math

from check_iges import cross, require
from print_iges import TRI, indexed_mesh


def subtract(p, q):
    return (p[0]-q[0], p[1]-q[1], p[2]-q[2])


def dot(p, q):
    return p[0]*q[0]+p[1]*q[1]+p[2]*q[2]


def positive(k, d, r2):
    """Exact sign of k - d/sqrt(r2), for r2 positive."""
    if d >= 0:
        return k > 0 and k*k*r2 > d*d
    return k >= 0 or k*k*r2 < d*d


def outward(n, tri, major):
    k = dot(n, tri[0])
    if not major:
        return k > 0
    # A common open half plane rules out the axis and bounds the range
    # of azimuth to less than pi. On that range n.xy dot e_r attains
    # its maximum either at a vertex or along n.xy itself.
    if not any(min(axis) > 0 or max(axis) < 0 for axis in list(zip(*tri))[:2]):
        return False
    a, b, _ = n
    if k > 0 and k*k > major*major*(a*a+b*b):
        return True
    side = [a*y-b*x for x,y,_ in tri]
    along = [a*x+b*y for x,y,_ in tri]
    if min(side) < 0 < max(side) and max(along) > 0:
        return False
    return all(positive(k, major*d, x*x+y*y) for d,(x,y,_) in zip(along, tri))


def integers(path):
    if path.suffix == ".3mf":
        points, triangles = indexed_mesh(path, Decimal)
    else:
        ids, triangles = {}, []
        for rec in TRI.iter_unpack(memoryview(path.read_bytes())[84:]):
            triangles.append(tuple(ids.setdefault(rec[i:i+3], len(ids)) for i in (3,6,9)))
        points = list(ids)
    # Represent both the binary32 and the decimal files exactly, including
    # a rational point on the torus centreline with azimuth (3/5, 4/5).
    scale = 5
    for p in points:
        for value in p:
            scale = math.lcm(scale, value.as_integer_ratio()[1])

    def convert(x):
        num, den = x.as_integer_ratio()
        return num*(scale//den)
    return [tuple(map(convert, p)) for p in points], triangles, scale


def certify(path, radius):
    points, triangles, scale = integers(path)
    major = int(radius)*scale
    require(int(radius) == radius, "requires integer major radius")
    origin = (3*major//5, 4*major//5, 0)
    direction = (3, 4, 2)
    hits = 0
    for i, j, k in triangles:
        a,b,c = points[i], points[j], points[k]
        n = cross(subtract(b,a),subtract(c,a))
        require(outward(n,(a,b,c),major), ("unresolved orientation",i,j,k))
        # On this ray, all transverse crossings must have positive sign.
        # A parallel face containing a point of the ray would violate the
        # strict outward test above.
        if dot(n,direction) <= 0:
            continue
        a,b,c = subtract(a,origin),subtract(b,origin),subtract(c,origin)
        if dot(n,a) <= 0:
            continue
        signs = [dot(direction,cross(p,q)) for p,q in ((a,b),(b,c),(c,a))]
        if min(signs) >= 0:
            require(min(signs) > 0, "degree ray touches a mesh edge")
            hits += 1
    require(hits == 1, ("radial degree",hits))
    return dict(radial_degree=hits, positive_triangles=len(triangles))


def correspondence(path, case, parameters):
    """Sample both representations at paired angles. A positive radial
    degree-one check establishes the correspondence over the entire mesh.
    This maximum only covers vertices, edge midpoints and centroids."""
    if path.suffix == ".3mf":
        points, triangles = indexed_mesh(path)
        rows = ((points[i], points[j], points[k]) for i,j,k in triangles)
    else:
        records = TRI.iter_unpack(memoryview(path.read_bytes())[84:])
        rows = ((row[3:6], row[6:9], row[9:12]) for row in records)
    if case.startswith("T"):
        major, minor, amp, n, m, phase = parameters

        def distance(x,y,z):
            u = math.atan2(y,x)
            w = math.hypot(x,y)-major
            v = math.atan2(z,w)
            return abs(math.hypot(w,z)-minor-amp*math.cos(n*u+m*v+phase))
    else:
        radius, amp, k, phase, *extra = parameters

        def distance(x,y,z):
            length = math.hypot(x,y,z)
            u = math.atan2(y,x)
            cos_lat = math.hypot(x,y)/length
            r = radius + amp*cos_lat**k*math.cos(k*u+phase)
            if extra:
                elevation, bands = extra
                r += elevation*cos_lat**2*math.cos(2*bands*math.asin(z/length))
            return abs(length-r)

    vertex = edge = centre = 0.
    for a,b,c in rows:
        vertex = max(vertex, distance(*a), distance(*b), distance(*c))
        for p,q in ((a,b),(b,c),(c,a)):
            edge = max(edge, distance(*((s+t)/2 for s,t in zip(p,q))))
        centre = max(centre, distance(*((s+t+u)/3 for s,t,u in zip(a,b,c))))
    return dict(vertex_mm=vertex, edge_midpoint_mm=edge, centroid_mm=centre)
