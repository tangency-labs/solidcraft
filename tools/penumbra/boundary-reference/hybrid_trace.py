"""End-to-end, opt-in anchored ray fixture: exact BVH, GPU interval, exact replay."""
from dataclasses import dataclass
from fractions import Fraction as Q
import struct
from math import isfinite
from boundary import Unresolved
from candidate_queue import Bound,decide,exact_refine


@dataclass(frozen=True)
class Node:
    lo:tuple
    hi:tuple
    children:tuple
    leaves:tuple

def _bounds(t):
    return tuple(tuple(m(v[k] for v in t.vertices) for k in range(3)) for m in (min,max))

def build(triangles,leaf_size=8):
    if not 1<=leaf_size<=128: raise ValueError('invalid BVH leaf size')
    ts=tuple(triangles)
    if not ts or len(ts)!=len({t.primitive for t in ts}):
        raise Unresolved('expected unique stable primitive identities')
    def split(items):
        lo=tuple(min(b[0][i] for t,b in items) for i in range(3))
        hi=tuple(max(b[1][i] for t,b in items) for i in range(3))
        if len(items)<=leaf_size: return Node(lo,hi,(),tuple(items))
        k=max(range(3),key=lambda j:hi[j]-lo[j])
        items.sort(key=lambda t:(t[1][0][k]+t[1][1][k],t[0].primitive))
        m=len(items)//2
        return Node(lo,hi,(split(items[:m]),split(items[m:])),())
    return split([(t,_bounds(t)) for t in ts])

def enclosing_depth(origin,d,lower,upper):
    near,far=Q(0),None
    for (a,b),dv,l,h in zip(origin,d,lower,upper):
        if not dv:
            if b<l or a>h: return
            continue
        p,q=((l-b)/dv,(h-a)/dv) if dv>0 else ((h-a)/dv,(l-b)/dv)
        near=max(near,p)
        far=q if far is None else min(far,q)
        if near>far: return
    return near,far

def trace(continuation,triangles,revision,gpu,capacity=32,certified_bonds=frozenset()):
    """No root can be manufactured from GPU words. GPU stage is optional and isolated."""
    if revision!=continuation.revision: raise Unresolved('stale immutable BVH revision')
    ts=tuple(triangles)
    index={t.primitive:t for t in ts}
    if any(index.get(h.triangle.primitive)!=h.triangle for h in continuation.previous.hits):
        raise Unresolved('previous event no longer exists in retained geometry')
    ray=continuation.ray
    words=continuation.words
    counts=dict(visited=0,submitted=0,retained=0,exact_replayed=0)
    if words is None:
        if len(ts)>capacity: raise Unresolved('precision queue overflow is not a miss')
        return continuation.first_event(ts,revision,certified_bonds),counts|{'exact_replayed':len(ts)}
    spatial=build(ts)
    coord=words.enclose()
    candidates=[]
    def visit(n):
        counts['visited']+=1
        if enclosing_depth(coord,ray.direction,n.lo,n.hi) is None: return
        for c in n.children: visit(c)
        for t,(a,b) in n.leaves:
            bb=enclosing_depth(coord,ray.direction,a,b)
            if bb is not None: candidates.append((t,bb))
    visit(spatial)
    previous={t.triangle.primitive for t in continuation.previous.hits}
    if not previous.issubset({t.primitive for t,b in candidates}):
        raise Unresolved('conservative traversal lost its source boundary')
    qualified=[]
    bounds=[]
    for t,(lower,_) in candidates:
        if t.primitive in previous:
            # Even exact zero requires event provenance. No hit is erased
            # here by geometric proximity or stable ID alone.
            bounds.append(Bound(t.primitive,'defer',Q(0)))
            continue
        row=(words.base,words.hi,words.lo,words.radius,ray.direction,*t.vertices)
        flat=tuple(v for axis in row for v in (*axis,0))
        try:
            packed=struct.pack('<32f',*flat)
            retained=struct.unpack('<32f',packed)
            same=all(Q(x)==y for x,y in zip(retained,flat))
        except (OverflowError,struct.error,ValueError):
            same=False
        if not same:
            # Do not let the probe silently narrow the exact retained data.
            bounds.append(Bound(t.primitive,'defer',lower))
        else:
            qualified.append((t,lower,packed))
    counts['submitted']=len(qualified)
    if len(qualified)>10_000:
        raise Unresolved('fixture GPU candidate budget exceeded')
    if qualified:
        _,raw=gpu(b''.join(p for _,_,p in qualified))
        answers=list(struct.iter_unpack('<4f',raw))
        if len(answers)!=len(qualified): raise Unresolved('incomplete GPU predicate receipt')
        for (t,lower,_),(state,entry,lo,hi) in zip(qualified,answers):
            if not all(map(isfinite,(state,entry,lo,hi))):
                raise Unresolved('non-finite GPU predicate record')
            if state==0:
                bounds.append(Bound(t.primitive,'miss'))
            elif state==1 and entry in (0,1):
                bounds.append(Bound(t.primitive,'hit',max(Q(lo),lower),Q(hi),bool(entry)))
            elif state==2:
                bounds.append(Bound(t.primitive,'defer',lower))
            else:
                raise Unresolved('invalid GPU predicate status')
    decision=decide(bounds,capacity)
    counts['retained']=sum(b.kind!='miss' for b in bounds)
    counts['exact_replayed']=len(decision.candidates)
    return exact_refine(ray,index,decision,occupied=continuation.medium,
                        previous=continuation.previous,certified_bonds=certified_bonds),counts
