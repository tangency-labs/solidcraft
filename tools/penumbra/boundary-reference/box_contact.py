"""Exact admission reference for contacts between certified rectangular solids."""
from collections import Counter
from dataclasses import dataclass
from fractions import Fraction as Q
from itertools import product
from boundary import Unresolved, cross, sub

@dataclass(frozen=True)
class Solid:
    owner:int
    material:str
    revision:str
    lo:tuple
    hi:tuple

    def inside(self,point):
        if len(point)!=3: raise ValueError("expected XYZ")
        return all(a<Q(p)<b for a,p,b in zip(self.lo,point,self.hi))

def certify_box(triangles,revision):
    ts=tuple(triangles)
    if not revision: raise Unresolved('missing geometry revision')
    if len(ts)!=12 or len({t.primitive for t in ts})!=12:
        raise Unresolved('expected twelve uniquely identified box triangles')
    semantic={(t.owner,t.material) for t in ts}
    if len(semantic)!=1: raise Unresolved('mixed ownership or material within solid')
    vs={v for t in ts for v in t.vertices}
    axes=tuple((min(v[i] for v in vs),max(v[i] for v in vs)) for i in range(3))
    if len(vs)!=8 or vs!=set(product(*axes)):
        raise Unresolved('not a complete axis-aligned corner set')
    faces={}
    edge_dir=Counter()
    for t in ts:
        a,b,c=t.vertices
        n=cross(sub(b,a),sub(c,a))
        active=[i for i in range(3) if n[i]]
        if len(active)!=1:
            raise Unresolved('nonplanar or oblique face in box certification')
        i=active[0]; positive=n[i]>0
        if a[i]!=axes[i][positive]:
            raise Unresolved('face orientation is not outward')
        faces.setdefault((i,positive),[]).append(t)
        edge_dir.update(((a,b),(b,c),(c,a)))
    if len(faces)!=6 or any(len(v)!=2 for v in faces.values()):
        raise Unresolved('incomplete or duplicated box faces')
    for (i,_), (a,b) in faces.items():
        first,second=set(a.vertices),set(b.vertices)
        diag=tuple(first&second)
        if len(first|second)!=4 or len(diag)!=2 or not all(diag[0][j]!=diag[1][j] for j in range(3) if j!=i):
            raise Unresolved('face triangles do not partition a rectangle')
    if any(n!=1 or edge_dir[b,a]!=1 for (a,b),n in edge_dir.items()):
        raise Unresolved('box edge incidence does not close')
    owner,material=next(iter(semantic))
    return Solid(owner,material,revision,tuple(a[0] for a in axes),tuple(a[1] for a in axes))

@dataclass(frozen=True)
class Contact:
    kind:str
    lo:tuple
    hi:tuple
    axis:int|None=None
    a_positive:bool|None=None

def classify_pair(a,b):
    if a.owner==b.owner:
        raise Unresolved('contact needs two distinct owners')
    lo=tuple(max(x,y) for x,y in zip(a.lo,b.lo))
    hi=tuple(min(x,y) for x,y in zip(a.hi,b.hi))
    if any(x>y for x,y in zip(lo,hi)):
        return Contact('disjoint',lo,hi)
    flat=[i for i in range(3) if lo[i]==hi[i]]
    if not flat:
        return Contact('volume-overlap',lo,hi)
    if len(flat)>1:
        return Contact('edge-touch' if len(flat)==2 else 'point-touch',lo,hi)
    axis=flat[0]
    candidate=lo[axis]
    a_positive=a.hi[axis]==candidate and b.lo[axis]==candidate
    if not (a_positive or a.lo[axis]==candidate and b.hi[axis]==candidate):
        raise Unresolved('touching surfaces do not have opposite facing sides')
    return Contact('face-touch',lo,hi,axis,a_positive)

@dataclass(frozen=True)
class Bond:
    a:Solid
    b:Solid
    footprint:Contact

    def interior(self,point):
        if len(point)!=3: raise ValueError('expected XYZ')
        axis=self.footprint.axis
        return Q(point[axis])==self.footprint.lo[axis] and all(
            self.footprint.lo[i]<Q(point[i])<self.footprint.hi[i]
            for i in range(3) if i!=axis)

def certify_bond(a,b,authorized):
    # The certificate carries immutable geometry descriptions and revisions,
    # not just owner labels. Callers must certify both boxes in the same frame.
    required=frozenset(((a.owner,a.revision),(b.owner,b.revision)))
    if required!=authorized or {a.material,b.material}!={'dielectric','opaque'}:
        raise Unresolved('missing or stale dielectric/opaque contact authority')
    c=classify_pair(a,b)
    if c.kind!='face-touch':
        raise Unresolved('non-face contact is not a bond: '+c.kind)
    return Bond(a,b,c)
