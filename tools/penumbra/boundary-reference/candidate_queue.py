"""Exact model of when Penumbra may commit a fast hit or must refine."""
from dataclasses import dataclass
from fractions import Fraction as Q
from boundary import Unresolved, classify, intersection

@dataclass(frozen=True)
class Bound:
    primitive:int
    kind:str
    lo:Q|None=None
    hi:Q|None=None
    entry:bool|None=None

    def __post_init__(self):
        if self.primitive<0 or self.kind not in ('miss','hit','defer'):
            raise ValueError('invalid candidate certificate')
        if self.lo is not None: object.__setattr__(self,'lo',Q(self.lo))
        if self.hi is not None: object.__setattr__(self,'hi',Q(self.hi))
        if self.lo is not None and self.lo<0:
            raise ValueError('negative ray bound')
        if self.kind=='miss':
            if (self.lo,self.hi,self.entry)!=(None,None,None): raise ValueError('miss with hit metadata')
        elif self.kind=='hit':
            if self.lo is None or self.lo<=0 or self.hi is None or self.hi<self.lo or type(self.entry) is not bool:
                raise ValueError('certified hit needs a positive closed interval and orientation')
        elif self.hi is not None or self.entry is not None:
            raise ValueError('defer may only carry a conservative lower bound')

@dataclass(frozen=True)
class Decision:
    status:str
    candidates:tuple[int,...]

def decide(bounds,capacity):
    """Dominance over verified bounds, not a way to manufacture production certificates.

    All possible primitives must have been conservatively enumerated, or
    explicitly reduced by a certified subtree miss before calling this.
    """
    if not isinstance(capacity,int) or capacity<0:
        raise ValueError('invalid precision queue capacity')
    bounds=tuple(bounds)
    if len({b.primitive for b in bounds})!=len(bounds):
        raise Unresolved('duplicate primitive in boundary queue')
    viable=[b for b in bounds if b.kind!='miss']
    if not viable: return Decision('miss',())
    upper=min((b.hi for b in viable if b.kind=='hit'),default=None)
    kept=sorted((b for b in viable if upper is None or b.lo is None or b.lo<=upper),
                key=lambda b:b.primitive)
    if len(kept)==1 and kept[0].kind=='hit':
        return Decision('fast',(kept[0].primitive,))
    if len(kept)>capacity:
        return Decision('overflow',())
    return Decision('refine',tuple(b.primitive for b in kept))

def exact_refine(ray, candidates, decision, **media):
    """Reference queue replay. The mapping is the same immutable snapshot."""
    if decision.status=='overflow':
        raise Unresolved('precision queue overflow is not a miss')
    if decision.status=='miss': return None
    if decision.status not in ('fast','refine'):
        raise Unresolved('unknown precision queue status')
    if not all(i in candidates and candidates[i].primitive==i for i in decision.candidates):
        raise Unresolved('precision candidate identity not found in immutable snapshot')
    # Both paths replay exact hits for this reference. A production fast path
    # still requires certified surface provenance before changing medium.
    return classify(ray,[intersection(ray,candidates[i]) for i in decision.candidates],**media)
