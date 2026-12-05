"""Bounded conservative CPU enumeration of an immutable native Penumbra BVH.

The packed layout is the existing 144-byte triangle / 32-byte node ABI.
Certification proves structure and enclosure for the supplied buffers, not
that they represent the authored CAD scene. Traversal does not trust a GPU
hit or its nominal distance and cannot return a truncated candidate list.
"""
from dataclasses import dataclass
from fractions import Fraction as Q
import hashlib

import numpy as np

from boundary import Event, Hit, Ray, Triangle, Unresolved, classify, cross, dot, intersection_before
from continuation import Continuation

MAX_TRIANGLES = 1_250_000
TRIANGLE_BYTES = 144
NODE_BYTES = 32


class CandidateBudgetExceeded(Unresolved):
    """Conservative work stopped without proving a miss or returning a prefix."""


@dataclass(frozen=True)
class CandidatePacket:
    revision: str
    triangles: tuple
    visited: int


@dataclass(frozen=True)
class FirstEvent:
    candidates: CandidatePacket
    event: Event | None


@dataclass(frozen=True)
class FiniteVisibility:
    candidates: CandidatePacket
    # "clear", "opaque-blocked", or "needs-optical-transport"
    state: str
    event: Event | None
    blocker: tuple[Hit, ...] = ()


def intersects_box(ray, low, high, end):
    """Exact dyadic slabs; retain grazing/zero, reject the exclusive endpoint."""
    near, far = Q(0), end
    for o, d, a, b in zip(ray.origin, ray.direction, low, high, strict=True):
        a,b = Q(float(a)),Q(float(b))
        if not d:
            if o < a or o > b:
                return False
            continue
        x,y = (a-o)/d,(b-o)/d
        near = max(near, min(x,y))
        hi = max(x,y)
        far = hi if far is None else min(far,hi)
        if near > far:
            return False
    return end is None or near < end


@dataclass(frozen=True,init=False,slots=True,eq=False)
class CertifiedBvh:
    _revision:str
    _geometry:np.ndarray
    _box:np.ndarray
    _raw:np.ndarray

    def __init__(self, geometry, tree):
        if type(geometry) is not bytes or type(tree) is not bytes:
            raise TypeError("expected immutable packed geometry and tree bytes")
        n,g_rem = divmod(len(geometry),TRIANGLE_BYTES)
        m,t_rem = divmod(len(tree),NODE_BYTES)
        if g_rem or t_rem or not 1<=n<=MAX_TRIANGLES or not 1<=m<=2*n:
            raise Unresolved("invalid packed BVH shape")
        geo = np.frombuffer(geometry,dtype="<f4").reshape(n,36)
        raw = np.frombuffer(tree,dtype="<u4").reshape(m,8)
        box = raw.view("<f4")
        lower,upper = box[:,:3],box[:,4:7]
        starts,counts = raw[:,3].astype(np.int64),raw[:,7].astype(np.int64)
        if not (np.isfinite(lower).all() and np.isfinite(upper).all() and (lower<=upper).all()):
            raise Unresolved("invalid node bounds")
        internal = np.flatnonzero(counts==0)
        child = starts[internal]
        if np.any((child<=internal)|(child+1>=m)):
            raise Unresolved("copied, cyclic or out-of-range child")
        owners = np.bincount(np.concatenate((child,child+1)),minlength=m)
        if owners[0]!=0 or np.any(owners[1:]!=1):
            raise Unresolved("BVH nodes are missing or shared")
        for children in (child,child+1):
            if np.any(lower[children]<lower[internal]) or np.any(upper[children]>upper[internal]):
                raise Unresolved("parent bounds omit a child")
        leaves = np.flatnonzero(counts>0)
        leaves = leaves[np.argsort(starts[leaves],kind="stable")]
        a,c = starts[leaves],counts[leaves]
        if not len(leaves) or not np.all((c>=1)&(c<=4)) or a[0]!=0 or a[-1]+c[-1]!=n or np.any(a[1:]!=a[:-1]+c[:-1]):
            raise Unresolved("leaf ranges omit, duplicate or exceed retained geometry")
        owner = np.repeat(leaves,c)
        # Compare all triangle vertices to their own leaf; chunk intermediates.
        for first in range(0,n,65536):
            sl=slice(first,min(first+65536,n))
            for lane in (0,4,8):
                pt=geo[sl,lane:lane+3]
                if not np.isfinite(pt).all() or np.any(pt<lower[owner[sl]]) or np.any(pt>upper[owner[sl]]):
                    raise Unresolved("leaf bounds omit a retained vertex")
        digest=hashlib.sha256(b"Penumbra certified BVH v1\0")
        digest.update(len(geometry).to_bytes(8,"little"))
        digest.update(geometry)
        digest.update(tree)
        object.__setattr__(self,"_revision",digest.hexdigest())
        object.__setattr__(self,"_geometry",geo)
        object.__setattr__(self,"_box",box)
        object.__setattr__(self,"_raw",raw)

    @property
    def revision(self):
        return self._revision

    def enumerate(self, ray, *, end=None, max_nodes=20000, max_candidates=8192):
        """Return all intersected leaf slots, or fail closed on exhausted budget."""
        if not isinstance(ray,Ray):
            raise TypeError("expected exact optical Ray")
        if type(max_nodes) is not int or type(max_candidates) is not int or min(max_nodes,max_candidates)<1:
            raise ValueError("budgets must be positive integers")
        end=None if end is None else Q(end)
        if end is not None and end<=0:
            raise ValueError("finite endpoint must be positive")
        stack=[0]
        visited=0
        result=[]
        while stack:
            idx=stack.pop()
            visited+=1
            if visited>max_nodes:
                raise CandidateBudgetExceeded("BVH node budget exhausted; no candidate packet")
            box=self._box[idx]
            if not intersects_box(ray,box[:3],box[4:7],end):
                continue
            start,count=int(self._raw[idx,3]),int(self._raw[idx,7])
            if count:
                if len(result)+count>max_candidates:
                    raise CandidateBudgetExceeded("BVH candidate budget exhausted; no candidate packet")
                result.extend(range(start,start+count))
            else:
                stack.extend((start+1,start))
        return CandidatePacket(self.revision,tuple(sorted(result)),visited)

    def _triangle(self, index):
        record = self._geometry[index]
        raw_owner=float(record[3])
        if not raw_owner.is_integer() or not 1<=raw_owner<=MAX_TRIANGLES:
            raise Unresolved("invalid retained occurrence ID")
        ior=float(record[35])
        if not np.isfinite(ior) or ior<0:
            raise Unresolved("invalid retained glass tag")
        return Triangle(index,int(raw_owner),"dielectric" if ior>0 else "opaque",
            tuple(tuple(map(float,record[k:k+3])) for k in (0,4,8)))

    def owned_triangles(self, owner, *, limit=8192):
        """Bounded immutable inventory for one occurrence, not a visibility subset."""
        if type(owner) is not int or owner<1 or type(limit) is not int or limit<1:
            raise ValueError("invalid optical occurrence bound")
        slots=np.flatnonzero(self._geometry[:,3]==owner)
        if len(slots)>limit:
            raise CandidateBudgetExceeded("optical inventory exceeds the bounded search")
        return tuple(self._triangle(int(i)) for i in slots)

    def _boundary_candidates(self, ray, continuation, end, max_nodes, max_candidates):
        if continuation is not None and (not isinstance(continuation,Continuation) or
                continuation.revision!=self.revision or continuation.ray!=ray):
            raise Unresolved("stale or different continuation")
        previous=continuation.previous if continuation else None
        if continuation is not None and (
                not isinstance(previous,Event) or not previous.hits or previous.point!=ray.origin
                or type(continuation.medium) is not int
                or continuation.medium not in (previous.medium_before,previous.medium_if_transmitted)):
            raise Unresolved("invalid exact source event or medium")
        packet=self.enumerate(ray,end=end,max_nodes=max_nodes,max_candidates=max_candidates)
        by_slot={i:self._triangle(i) for i in packet.triangles}
        if previous is not None and any(by_slot.get(h.triangle.primitive)!=h.triangle for h in previous.hits):
            raise Unresolved("enumeration lost the owned exact source")
        limit=None if end is None else Q(end)
        hits=[intersection_before(ray,t,limit) for t in by_slot.values()]
        if previous is None and any(h is not None and not h.t for h in hits):
            raise Unresolved("initial ray touches an unowned boundary")
        return packet, hits, previous

    def first_event(self,ray,*,continuation=None,end=None,max_nodes=20000,max_candidates=8192):
        """Resolve the complete enumerated packet, with no nominal hit supplied.

        An input continuation must already be an authorized exact source in
        this immutable revision. It is not constructed from a GPU face hint.
        Bonded co-hits require a separate material/geometry authority and
        therefore refuse in this minimal path.
        """
        packet,hits,previous=self._boundary_candidates(ray,continuation,end,max_nodes,max_candidates)
        event=classify(ray,hits,occupied=continuation.medium if continuation else 0,previous=previous)
        if event is None and continuation is not None and continuation.medium:
            raise Unresolved("path has no boundary while still occupying a medium")
        return FirstEvent(packet,event)


    def finite_visibility(self, ray, *, end, continuation=None, max_nodes=20000,
                          max_candidates=8192):
        """Geometric visibility up to an exclusive finite source/receiver.

        An unambiguous front-facing opaque contact can block light inside a
        dielectric without claiming any opaque-in-medium surface BSDF. A
        dielectric crossing does not mean clear: it requires another
        certified segment along the transported ray. A segment that ends in
        a medium also needs optical context; this does not certify a light
        embedded in a dielectric, coincident owners, bonded interfaces, or
        complete bent connections.
        """
        if end is None:
            raise Unresolved("finite visibility requires an exclusive endpoint")
        packet,hits,previous=self._boundary_candidates(ray,continuation,end,max_nodes,max_candidates)
        medium=continuation.medium if continuation else 0
        if medium:
            # Do not silently drop a positive source hit. _boundary_candidates
            # has checked membership/revision; only proven group zeroes are
            # removed, just as in the material event classifier.
            used={h.triangle for h in previous.hits}
            survivors=tuple(h for h in hits if h is not None and not (h.t==0 and h.triangle in used))
            if any(h.t==0 for h in survivors):
                raise Unresolved("continuation touches an unconsumed interface")
            if survivors:
                t=min(h.t for h in survivors)
                nearest=tuple(h for h in survivors if h.t==t)
                first=nearest[0]
                if all(h.entry and h.triangle.material=="opaque"
                       and h.triangle.owner==first.triangle.owner
                       and not any(cross(h.normal,first.normal)) and dot(h.normal,first.normal)>0
                       for h in nearest):
                    return FiniteVisibility(packet,"opaque-blocked",None,nearest)
        event=classify(ray,hits,occupied=medium,previous=previous)
        if event is None:
            return FiniteVisibility(packet,"needs-optical-transport" if medium else "clear",None)
        if event.kind=="opaque-reflection":
            return FiniteVisibility(packet,"opaque-blocked",event,event.hits)
        return FiniteVisibility(packet,"needs-optical-transport",event)
