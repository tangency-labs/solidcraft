"""Exact conforming material partition for two already certified boxes."""
from collections import Counter
from dataclasses import dataclass
from fractions import Fraction as Q
from itertools import product
from math import prod
from boundary import Triangle, Unresolved
from box_contact import Solid, classify_pair

@dataclass(frozen=True)
class Patch:
    owner:int
    neighbor:int|None
    axis:int
    outward:int
    plane:Q
    uv:tuple
    provenance:str

    @property
    def key(self):
        return (self.axis,self.plane,self.uv)

    def mesh(self,first,material,contact_id=None):
        i=self.axis
        u,v=(i+1)%3,(i+2)%3
        (u0,u1),(v0,v1)=self.uv
        pts=[]
        for a,b in ((u0,v0),(u1,v0),(u1,v1),(u0,v1)):
            p=[None]*3
            p[i],p[u],p[v]=self.plane,a,b
            pts.append(tuple(p))
        if self.outward<0: pts=[pts[j] for j in (0,3,2,1)]
        return tuple(Triangle(first+k,self.owner,material,tuple(pts[j] for j in idx),contact_id)
                     for k,idx in enumerate(((0,1,2),(0,2,3))))

@dataclass(frozen=True)
class Partition:
    glass:Solid
    carrier:Solid
    volumes:tuple
    patches:tuple

    def triangles(self):
        # IDs are deterministic within this geometry revision. Opposite
        # material patches share a certified face key but different primitives.
        ids={key:i+1 for i,key in enumerate(sorted(set(p.key for p in self.patches if p.neighbor)))}
        result=[]
        for p in self.patches:
            mat='dielectric' if p.owner==self.glass.owner else 'opaque'
            result.extend(p.mesh(len(result),mat,ids.get(p.key) if p.neighbor else None))
        return result

def partition(glass,carrier,authorized):
    # This operation is an explicit modelling choice, never inferred from
    # coordinates alone. Matching owner labels without revisions are not enough.
    if (glass.material,carrier.material)!=('dielectric','opaque') or (
        authorized!=((glass.owner,glass.revision),(carrier.owner,carrier.revision),'opaque-priority')
    ):
        raise Unresolved('missing or stale opaque-priority partition authority')
    c=classify_pair(glass,carrier)
    if c.kind in ('edge-touch','point-touch'):
        raise Unresolved('nonmanifold material touch needs a separate policy')
    bounds=tuple(tuple(sorted(set(x))) for x in zip(glass.lo,glass.hi,carrier.lo,carrier.hi))
    cells={}
    totals={glass.owner:Q(0),carrier.owner:Q(0)}
    for q in product(*(range(len(x)-1) for x in bounds)):
        lo=tuple(bounds[k][j] for k,j in enumerate(q))
        hi=tuple(bounds[k][j+1] for k,j in enumerate(q))
        mid=tuple((a+b)/2 for a,b in zip(lo,hi))
        owner=carrier.owner if carrier.inside(mid) else glass.owner if glass.inside(mid) else None
        if owner is not None:
            cells[q]=(owner,lo,hi)
            totals[owner]+=prod(b-a for a,b in zip(lo,hi))
    if not all(totals.values()):
        raise Unresolved('partition would remove an authored material occurrence')
    patches=[]
    for q,(owner,lo,hi) in sorted(cells.items()):
        s=glass if owner==glass.owner else carrier
        for i in range(3):
            u,v=(i+1)%3,(i+2)%3
            for sign in (-1,1):
                n=list(q); n[i]+=sign
                peer=cells.get(tuple(n),(None,None,None))[0]
                if peer==owner: continue
                d=lo[i] if sign<0 else hi[i]
                where='authored-plane' if d==(s.lo[i] if sign<0 else s.hi[i]) else 'partition-interface'
                if where=='partition-interface' and peer is None:
                    raise Unresolved('internal cut has no adjacent material')
                patches.append(Patch(owner,peer,i,sign,d,((lo[u],hi[u]),(lo[v],hi[v])),where))
    result=Partition(glass,carrier,tuple(sorted(totals.items())),tuple(patches))
    interior={}
    for p in patches:
        if p.neighbor is not None: interior.setdefault(p.key,[]).append(p)
    for pair in interior.values():
        if len(pair)!=2:
            raise Unresolved('unpaired partition interface')
        a,b=pair
        if (a.owner,a.neighbor,a.outward)!=(b.neighbor,b.owner,-b.outward):
            raise Unresolved('invalid partition interface orientation or ownership')
    # A resolved result must be a closed conforming shell per material.
    edges=Counter((t.owner,a,b) for t in result.triangles()
                  for a,b in zip(t.vertices,t.vertices[1:]+t.vertices[:1]))
    if any(n!=1 or edges[owner,b,a]!=1 for (owner,a,b),n in edges.items()):
        raise Unresolved('partition produced degenerate or nonmanifold shell topology')
    return result
