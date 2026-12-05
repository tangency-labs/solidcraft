"""Bounded host reference for deferred Penumbra rays, not a desktop executor.

Workers are local/trusted. An immutable captured scene stays leased until the
worker releases its claim, including after cancellation or tile rollover.
Results can never enter a different tile, sample, bounce, or scene capture.
"""
from dataclasses import dataclass, field
from fractions import Fraction as Q
import hashlib
from itertools import islice
from threading import Lock

from boundary import Ray, Unresolved
from certified_bvh import CandidateBudgetExceeded, CertifiedBvh, FirstEvent
from continuation import Continuation


def _uint(value, upper=2**64-1):
    return type(value) is int and 0<=value<=upper


@dataclass(frozen=True)
class Scope:
    session:int
    serial:int
    generation:int
    tile_epoch:int

    def __post_init__(self):
        if not all(_uint(x) for x in (self.session,self.serial,self.generation,self.tile_epoch)):
            raise ValueError("invalid native job/tile scope")


@dataclass(frozen=True,eq=False)
class SceneLease:
    scope:Scope
    bvh:CertifiedBvh
    camera:bytes
    # True sampled tile bounds (global x, y, width, height).
    window:tuple
    samples:int
    depth:int

    def __post_init__(self):
        if not isinstance(self.scope,Scope) or not isinstance(self.bvh,CertifiedBvh):
            raise TypeError("expected a certified retained scene and native job scope")
        if type(self.camera) is not bytes or not 1<=len(self.camera)<=65536:
            raise ValueError("expected bounded immutable camera bytes")
        w=tuple(self.window)
        if len(w)!=4 or not all(_uint(v,2**32-1) for v in w) or min(w[2:])<1:
            raise ValueError("invalid sampled tile window")
        if any(o+d>2**32 for o,d in zip(w[:2],w[2:],strict=True)):
            raise ValueError("sampled tile coordinate overflow")
        if not _uint(self.samples,65535) or not _uint(self.depth,65535) or min(self.samples,self.depth)<1:
            raise ValueError("invalid sample/bounce envelope")
        object.__setattr__(self,"window",w)

    @property
    def camera_revision(self):
        return hashlib.sha256(self.camera).hexdigest()


@dataclass(frozen=True)
class Address:
    x:int
    y:int
    sample:int
    bounce:int

    def __post_init__(self):
        if not all(_uint(x,2**32-1) for x in (self.x,self.y,self.sample,self.bounce)):
            raise ValueError("invalid sampled pixel/ray address")


@dataclass(frozen=True,eq=False)
class Request:
    lease:SceneLease
    address:Address
    ray:Ray
    end:Q|None
    source:Continuation|None


@dataclass(frozen=True,eq=False)
class Claim:
    request:Request
    attempt:int


@dataclass(frozen=True, slots=True)
class _Completion:
    # Private local-worker witness, not authentication across process or GPU.
    claim:Claim
    state:str
    receipt:FirstEvent|None
    detail:str|None


@dataclass(frozen=True)
class Result:
    claim:Claim
    state:str
    receipt:FirstEvent|None = None
    detail:str|None = None
    _exact:_Completion|None = field(default=None,repr=False,compare=False)


def _completed(claim,state,receipt=None,detail=None):
    return Result(claim,state,receipt,detail,_Completion(claim,state,receipt,detail))


def resolve(claim, *, max_nodes=20000, max_candidates=8192):
    """Perform exact bounded work with no input target face or mutable scene."""
    r=claim.request
    try:
        hit=r.lease.bvh.first_event(r.ray,continuation=r.source,end=r.end,
                                    max_nodes=max_nodes,max_candidates=max_candidates)
        return _completed(claim,"hit" if hit.event is not None else "miss",hit)
    except CandidateBudgetExceeded as e:
        return _completed(claim,"retry",detail=str(e))
    except Unresolved as e:
        return _completed(claim,"refused",detail=str(e))


class DeferredQueue:
    def __init__(self,lease,capacity,*,history_limit=65536):
        if not isinstance(lease,SceneLease):
            raise TypeError("expected scene lease")
        if not _uint(capacity,65535) or capacity<1:
            raise ValueError("invalid fallback queue capacity")
        if not _uint(history_limit,2**20) or history_limit<capacity:
            raise ValueError("invalid completed-address budget")
        self._history_limit=history_limit
        self._completed=set()
        self._lock=Lock()
        self._capacity=capacity
        self._lease=lease
        self._last_epoch=lease.scope.tile_epoch
        self._ready={}
        self._active={}
        self._retired=set()

    def submit(self,address,ray,*,end=None,source=None,expected_lease=None):
        request,=self.submit_batch(((address,ray,end,source),),expected_lease=expected_lease)
        return request

    def submit_batch(self,items,*,expected_lease=None):
        """Validate all rays before admitting any, under the active lease lock."""
        specs=tuple(islice(iter(items),self._capacity+1))
        if len(specs)>self._capacity:
            raise CandidateBudgetExceeded("deferred batch exceeds capacity; no requests accepted")
        with self._lock:
            lease=self._lease
            if lease is None:
                raise Unresolved("deferred queue is canceled")
            if expected_lease is not None and lease is not expected_lease:
                raise Unresolved("decoded ray belongs to a stale scene lease")
            pending=len(self._ready)+len(self._active)
            addresses=set()
            staged=[]
            x,y,w,h=lease.window
            for address,ray,end,source in specs:
                if not isinstance(address,Address) or not isinstance(ray,Ray):
                    raise TypeError("expected a sampled address and exact ray")
                cut=None if end is None else Q(end)
                if cut is not None and cut<=0:
                    raise ValueError("finite endpoint must be positive")
                if not (x<=address.x<x+w and y<=address.y<y+h and
                        address.sample<lease.samples and address.bounce<lease.depth):
                    raise Unresolved("ray is outside the active tile/sample/bounce scope")
                if source is not None and (not isinstance(source,Continuation) or source.ray!=ray or
                                          source.revision!=lease.bvh.revision):
                    raise Unresolved("stale or different transported source")
                if address in addresses or address in self._ready or address in self._active or address in self._completed:
                    raise Unresolved("duplicate deferred sampled ray")
                addresses.add(address)
                staged.append(Request(lease,address,ray,cut,source))
            if pending+len(self._completed)+len(staged)>self._history_limit:
                raise CandidateBudgetExceeded("completed-address ledger full; rotate before accepting new work")
            if pending+len(self._retired)+len(staged)>self._capacity:
                raise CandidateBudgetExceeded("deferred queue full; no request accepted")
            self._ready.update((r.address,(r,0)) for r in staged)
            return tuple(staged)

    def claim(self):
        with self._lock:
            if not self._ready:
                return None
            address=next(iter(self._ready))
            request,previous=self._ready.pop(address)
            claim=Claim(request,previous+1)
            self._active[address]=claim
            return claim

    def publish(self,result):
        """Return a terminal result, None on retry, or refuse a mismatched claim."""
        if not isinstance(result,Result) or not isinstance(result.claim,Claim):
            raise TypeError("expected owned fallback result")
        c=result.claim
        r=c.request
        with self._lock:
            if c in self._retired:
                self._retired.remove(c)
                raise Unresolved("retired claim released; no output published")
            if self._lease is not r.lease or self._active.get(r.address) is not c:
                raise Unresolved("stale, duplicate or unowned fallback claim")
            if result.state not in ("hit","miss","refused","retry"):
                raise Unresolved("unknown fallback result state")
            if result.state in ("hit","miss"):
                if not isinstance(result.receipt,FirstEvent) or result.receipt.candidates.revision!=r.lease.bvh.revision:
                    raise Unresolved("foreign geometry receipt")
                event=result.receipt.event
                expected_medium=r.source.medium if r.source is not None else 0
                if ((event is None and expected_medium!=0) or
                        (event is not None and event.medium_before!=expected_medium)):
                    raise Unresolved("inconsistent fallback medium")
                if (event is None)!=(result.state=="miss") or (event is not None and
                     (not event.hits or any(h.triangle.primitive not in result.receipt.candidates.triangles
                       or h.t<0 or (r.end is not None and h.t>=r.end) or r.ray.at(h.t)!=event.point
                       for h in event.hits))):
                    raise Unresolved("inconsistent fallback event or ray")
            elif result.receipt is not None:
                raise Unresolved("nonterminal/refused work cannot carry an event")
            # A matching geometry revision does not prove which exclusive
            # horizon or captured ray produced a receipt. Keep the emitted
            # immutable result associated with its original live claim.
            exact=result._exact
            if (type(exact) is not _Completion or exact.claim is not c
                    or exact.state!=result.state or exact.receipt is not result.receipt
                    or exact.detail!=result.detail):
                raise Unresolved("result is not the exact completion of this claim")
            del self._active[r.address]
            if result.state=="retry":
                self._ready[r.address]=(r,c.attempt)
                return None
            self._completed.add(r.address)
            return result

    def rotate(self,lease=None):
        """Invalidate the old tile; outstanding workers still own their leases."""
        with self._lock:
            if lease is not None and (not isinstance(lease,SceneLease) or
                                      lease.scope.tile_epoch<=self._last_epoch):
                raise Unresolved("new tile needs a strictly newer lease epoch")
            self._retired.update(self._active.values())
            self._active.clear()
            self._ready.clear()
            self._completed.clear()
            self._lease=lease
            if lease is not None:
                self._last_epoch=lease.scope.tile_epoch
