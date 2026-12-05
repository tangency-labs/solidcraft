"""Exact CPU reference for ordered optical boundary events, not a render hot path."""
from dataclasses import dataclass
from fractions import Fraction as Q
import struct

ZERO, ONE = Q(0), Q(1)

def f32(n):
    return struct.unpack('<f', struct.pack('<f', n))[0]

def qvec(p):
    p = tuple(Q(v) for v in p)
    if len(p) != 3: raise ValueError('expected XYZ')
    return p

def plus(a,b): return tuple(x+y for x,y in zip(a,b))
def sub(a,b): return tuple(x-y for x,y in zip(a,b))
def dot(a,b): return sum(x*y for x,y in zip(a,b))
def scale(a,s): return tuple(x*s for x in a)
def cross(a,b): return tuple(a[(i+1)%3]*b[(i+2)%3]-a[(i+2)%3]*b[(i+1)%3] for i in range(3))

class Unresolved(ValueError):
    """Geometry or medium ownership is ambiguous or inconsistent."""

@dataclass(frozen=True)
class Triangle:
    primitive: int
    owner: int
    material: str
    vertices: tuple
    bonded_support: int | None = None

    def __post_init__(self):
        if self.material not in ('opaque','dielectric') or self.owner <= 0:
            raise ValueError('invalid owner or material')
        vertices = tuple(qvec(v) for v in self.vertices)
        if len(vertices) != 3 or not any(cross(sub(vertices[1],vertices[0]),sub(vertices[2],vertices[0]))):
            raise Unresolved('degenerate triangle')
        object.__setattr__(self,'vertices',vertices)

@dataclass(frozen=True)
class Ray:
    origin: tuple
    direction: tuple

    def __post_init__(self):
        origin, direction = qvec(self.origin), qvec(self.direction)
        if not any(direction): raise ValueError('zero direction')
        object.__setattr__(self,'origin',origin)
        object.__setattr__(self,'direction',direction)

    @classmethod
    def from_words(cls, hi, low, direction):
        return cls(plus(qvec(hi),qvec(low)),direction)

    def at(self,t): return plus(self.origin,scale(self.direction,t))

@dataclass(frozen=True)
class Hit:
    triangle: Triangle
    t: Q
    barycentric: tuple
    signed_cosine_numerator: Q
    normal: tuple

    @property
    def entry(self): return self.signed_cosine_numerator < 0

def intersection(ray, tri, *, t_min=ZERO, t_max=None):
    """Exact Möller–Trumbore in triangle-local differences over retained numbers.

    Coordinates, any carry words and direction are exact rationals. A singleton
    triangle is not a topology certificate. Edges are included; callers must
    resolve ownership across all candidates at the exact same parameter.
    """
    a,b,c=tri.vertices
    e1,e2=sub(b,a),sub(c,a)
    n=cross(e1,e2)
    p=cross(ray.direction,e2)
    det=dot(e1,p)
    rel=sub(ray.origin,a)
    if not det:
        # Keep coplanarity visible; a caller must either supply an exact
        # planar traversal policy or reject before making a medium transition.
        if not dot(rel,n): raise Unresolved('coplanar trajectory')
        return None
    q=cross(rel,e1)
    u=dot(rel,p)/det
    v=dot(ray.direction,q)/det
    w=ONE-u-v
    if min(u,v,w)<0: return None
    t=dot(e2,q)/det
    if t<t_min or (t_max is not None and t>t_max): return None
    return Hit(tri,t,(w,u,v),dot(ray.direction,n),n)

def intersection_before(ray, tri, end=None):
    """Intersect a forward transport segment with an exclusive upper limit."""
    hit=intersection(ray,tri,t_max=end)
    return None if hit is not None and end is not None and hit.t==end else hit


@dataclass(frozen=True)
class Event:
    kind: str
    # Candidate hits are kept so no patch can discard material/face identity.
    hits: tuple
    point: tuple
    medium_before: int
    medium_if_transmitted: int

    def next_ray(self,direction):
        """Keep the rational hit point, not a guessed epsilon displacement."""
        return Ray(self.point,direction)

def classify(ray, hits, occupied=0, certified_bonds=frozenset(), previous=None):
    """Resolve the closest event. certified_bonds is an authority supplied by
    scene preflight, not guessed from a coincident distance or artwork names.
    """
    hits=tuple(h for h in hits if h is not None)
    if previous is not None:
        if previous.point!=ray.origin:
            raise Unresolved('continuation origin does not match the previous event')
        incident_triangles={p.triangle for p in previous.hits}
        def consumed(h):
            return h.t==ZERO and h.triangle in incident_triangles
        hits=tuple(h for h in hits if not consumed(h))
        if any(h.t==ZERO for h in hits):
            raise Unresolved('continuation touches an unconsumed interface')
    if not hits: return None
    t=min(h.t for h in hits)
    nearest=tuple(sorted((h for h in hits if h.t==t),key=lambda h:h.triangle.primitive))
    first=nearest[0]
    owners={(h.triangle.owner,h.triangle.material) for h in nearest}
    if len(owners)>1:
        bond_ids={h.triangle.bonded_support for h in nearest}
        pair=frozenset(owners)
        if (len(bond_ids)==1 and (next(iter(bond_ids)),pair) in certified_bonds and
            len(owners)==2 and len(nearest)==2 and
            all(min(h.barycentric)>0 for h in nearest)):
            g,m=next((x for x in [(first,nearest[1]),(nearest[1],first)] if
                      x[0].triangle.material=='dielectric' and x[1].triangle.material=='opaque'),(None,None))
            if (g is not None and occupied==g.triangle.owner and not g.entry and m.entry
                and not any(cross(g.normal,m.normal)) and dot(g.normal,m.normal)<0):
                return Event('bonded-reflection',nearest,ray.at(t),occupied,occupied)
        raise Unresolved('coincident owners without applicable contact certificate')
    if any(h.entry!=first.entry or any(cross(h.normal,first.normal)) or
           dot(h.normal,first.normal)<=0 for h in nearest):
        raise Unresolved('noncoplanar or oppositely oriented exact edge')
    owner,kind=next(iter(owners))
    if kind=='opaque':
        if occupied or not first.entry: raise Unresolved('impossible opaque boundary orientation')
        return Event('opaque-reflection',nearest,ray.at(t),0,0)
    if first.entry and occupied==0:
        return Event('glass-entry',nearest,ray.at(t),0,owner)
    if not first.entry and occupied==owner:
        return Event('glass-exit',nearest,ray.at(t),owner,0)
    raise Unresolved('inconsistent medium transition')
