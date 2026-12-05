"""Conservative copy-only clearance witness for an axis-aligned box cradle.

This does not certify bonded contact or optical transport. It reports a
separate deliberately gapped diagnostic and never writes an input mesh.
"""
from collections import Counter
import itertools
import math
from fractions import Fraction


def section(triangles, top):
    """Enumerate vertices of every closed polygon clipped to z <= top."""
    z = Fraction(top)
    for i,tri in enumerate(triangles):
        if i >= 100_000 or len(tri)!=3 or any(len(q)!=3 for q in tri):
            raise ValueError("glass witness must be a bounded triangle inventory")
        p = [tuple(map(Fraction, q)) for q in tri]
        for a, b in zip(p, p[1:] + p[:1]):
            if a[2] <= z:
                yield a
            if (a[2] < z < b[2]) or (b[2] < z < a[2]):
                t = (z - a[2]) / (b[2] - a[2])
                yield tuple(a[i] + t * (b[i] - a[i]) for i in range(3))


def pocket(glass, outer, clearance=0.05):
    """Keep the original box envelope while carving one top-access pocket."""
    lo, hi = outer
    if not (math.isfinite(clearance) and 0.001 <= clearance <= 1.
            and len(lo) == len(hi) == 3
            and all(math.isfinite(a) and math.isfinite(b) and a < b for a,b in zip(lo,hi))):
        raise ValueError("invalid box or clearance")
    # Include near-rim fragments too: a toroid point just above the old top
    # can still be closer than the requested clearance to a pocket lip.
    cap = list(section(glass, math.nextafter(hi[2] + clearance, math.inf)))
    if not cap or min(p[2] for p in cap) >= hi[2]:
        raise ValueError("no transverse cut requiring a clearance pocket")
    low = tuple(math.nextafter(float(min(p[i] for p in cap)) - clearance, -math.inf) for i in range(3))
    high = tuple(math.nextafter(float(max(p[i] for p in cap)) + clearance, math.inf) for i in range(2))
    if not (all(lo[i] < low[i] < high[i] < hi[i] for i in range(2)) and lo[2] < low[2] < hi[2]):
        raise ValueError("pocket is not strictly inset from the box sides and base")
    grids = ((lo[0],low[0],high[0],hi[0]),(lo[1],low[1],high[1],hi[1]),(lo[2],low[2],hi[2]))
    kept = set(itertools.product(range(3),range(3),range(2))) - {(1,1,1)}
    positions, indices, lookup = [], [], {}

    def vertex(key):
        if key not in lookup:
            lookup[key] = len(positions)
            positions.append(tuple(grids[axis][j] for axis,j in enumerate(key)))
        return lookup[key]

    for cell in sorted(kept):
        for axis in range(3):
            u,v = (axis+1)%3, (axis+2)%3
            for sign in (-1,1):
                neighbor = list(cell)
                neighbor[axis] += sign
                if tuple(neighbor) in kept:
                    continue
                quad=[]
                for du,dv in ((0,0),(1,0),(1,1),(0,1)):
                    key=list(cell); key[axis]+=int(sign==1)
                    key[u]+=du; key[v]+=dv
                    quad.append(vertex(tuple(key)))
                if sign < 0:
                    quad.reverse()
                a,b,c,d=quad
                indices += [(a,b,c),(a,c,d)]
    edges=Counter((a,b) for t in indices for a,b in zip(t,t[1:]+t[:1]))
    assert all(n == 1 and edges[b,a] == 1 for (a,b),n in edges.items())
    # Independent divergence theorem control: exact dyadic vertices and
    # outward winding must conserve the retained volume.
    w=[tuple(map(Fraction,p)) for p in positions]
    probed=sum(sum(w[a][i]*(w[b][(i+1)%3]*w[c][(i+2)%3]-w[b][(i+2)%3]*w[c][(i+1)%3])
                   for i in range(3)) for a,b,c in indices)/6
    full=math.prod(Fraction(b)-Fraction(a) for a,b in zip(lo,hi))
    removed=math.prod(Fraction(b)-Fraction(a) for a,b in zip(low,(*high,hi[2])))
    assert 0 < removed < full and probed == full - removed
    return positions,indices,{"pocket_min_mm":low,"pocket_max_mm":(*high,hi[2]),
        "triangle_count":len(indices),"removed_mm3":float(removed),
        "removed_fraction":float(removed/full),"clipped_polygon_vertices":len(cap),
        "clearance_mm":clearance}
