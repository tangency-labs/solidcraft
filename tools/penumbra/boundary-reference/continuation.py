"""CPU reference for a provable surface-anchored continuation; not a GPU hot path."""
from dataclasses import dataclass
from fractions import Fraction as Q
import math
import struct
from boundary import Event,Ray,Triangle,Unresolved,classify,dot,f32,intersection,qvec

def _f32_word(q):
    try:
        f=f32(q)
    except (OverflowError,struct.error) as error:
        raise Unresolved('local origin is outside the binary32 fast lane') from error
    if not math.isfinite(f):
        raise Unresolved('non-finite origin word')
    return f

def _next_up(x):
    if x==0.0: return struct.unpack('<f',struct.pack('<I',1))[0]
    n=struct.unpack('<I',struct.pack('<f',x))[0]
    f=struct.unpack('<f',struct.pack('<I',n+(1 if x>0 else -1)))[0]
    if not math.isfinite(f): raise Unresolved('residual is outside the binary32 fast lane')
    return f

def up(q):
    f=_f32_word(q)
    if Q(f)<q: f=_next_up(f)
    assert Q(f)>=q
    return f

@dataclass(frozen=True)
class OriginWords:
    base: tuple
    hi: tuple
    lo: tuple
    radius: tuple

    def __post_init__(self):
        # Direct retained-buffer construction must not let Python float
        # addition silently downgrade the exact slab reference.
        object.__setattr__(self,'base',qvec(self.base))
        for field in ('hi','lo','radius'):
            words=qvec(getattr(self,field))
            if any(Q(_f32_word(v))!=v for v in words):
                raise ValueError('origin enclosure words must be retained binary32 values')
            if field=='radius' and any(v<0 for v in words):
                raise ValueError('origin enclosure radius cannot be negative')

    @classmethod
    def from_point(cls,base,exact):
        base,exact=qvec(base),qvec(exact)
        local=tuple(a-b for a,b in zip(exact,base))
        hi=tuple(_f32_word(x) for x in local)
        lo=tuple(_f32_word(x-Q(h)) for x,h in zip(local,hi))
        radius=tuple(up(abs(x-Q(h)-Q(l))) for x,h,l in zip(local,hi,lo))
        return cls(base,hi,lo,radius)

    def enclose(self):
        return tuple((b+Q(h)+Q(l)-Q(e),b+Q(h)+Q(l)+Q(e))
                     for b,h,l,e in zip(self.base,self.hi,self.lo,self.radius))

    def may_hit_box(self,direction,lower,upper):
        """Conservative forward slabs for an axis-aligned exact geometry box."""
        lower,upper=qvec(lower),qvec(upper)
        if any(a>b for a,b in zip(lower,upper)):
            raise ValueError('inverted geometry bounds')
        dd=qvec(direction)
        if not any(dd): raise ValueError('zero direction')
        near,far=Q(0),None
        for (olo,ohi),d,blo,bhi in zip(self.enclose(),dd,lower,upper):
            if not d:
                if ohi<blo or olo>bhi: return False
                continue
            t0,t1=(blo-ohi)/d,(bhi-olo)/d
            if d<0: t0,t1=t1,t0
            near=max(near,t0)
            far=t1 if far is None else min(far,t1)
            if near>far: return False
        return True

@dataclass(frozen=True)
class Continuation:
    revision: object
    previous: Event
    ray: Ray
    medium: int
    words: OriginWords | None

    @classmethod
    def from_first_hit(cls, incident, reported, out_direction, branch, revision,
                       inventory, *, prior=None, certified_bonds=frozenset()):
        """Check the reported event is first over a complete, trusted inventory.

        The caller owns inventory completeness and revision authority. A partial
        BVH enumeration cannot obtain the same assurance by merely omitting
        earlier geometry. A previous continuation is required when the
        incident ray starts on an already consumed boundary.
        """
        triangles = tuple(inventory)
        if not triangles:
            raise Unresolved('missing complete incident inventory')
        if prior is not None:
            if incident != prior.ray:
                raise Unresolved('incident ray does not match the previous continuation')
            first = prior.first_event(triangles, revision, certified_bonds)
        else:
            if len({t.primitive for t in triangles}) != len(triangles):
                raise Unresolved('duplicate primitive in incident enumeration')
            first = classify(incident, [intersection(incident, t) for t in triangles],
                             certified_bonds=certified_bonds)
            if first is not None and not first.hits[0].t:
                raise Unresolved('incident origin needs previous boundary ownership')
        if first is None or reported != first:
            raise Unresolved('reported point is not the first incident event')
        return cls.from_hit(incident, first, out_direction, branch, revision)

    @classmethod
    def from_hit(cls,incident,event,out_direction,branch,revision):
        """Validate a supplied event locally; this does not prove it was first."""
        if not event.hits: raise Unresolved('cannot continue an empty boundary event')
        if branch not in ('reflect','transmit'): raise ValueError('unknown scatter branch')
        if branch=='transmit' and event.kind not in ('glass-entry','glass-exit'):
            raise Unresolved('event has no transmission branch')
        outgoing=Ray(event.point,out_direction)
        for hit in event.hits:
            # Verify the exact hit and reconstruction, not just a body/face label.
            if intersection(incident,hit.triangle)!=hit or incident.at(hit.t)!=event.point:
                raise Unresolved('event point is not on its recorded incident ray')
            reconstructed=tuple(sum(w*v[k] for w,v in zip(hit.barycentric,hit.triangle.vertices))
                                for k in range(3))
            if reconstructed!=event.point:
                raise Unresolved('incident triangle does not reconstruct the event point')
            outgoing_side=dot(hit.normal,outgoing.direction)
            entering=hit.signed_cosine_numerator<0
            if not outgoing_side or (outgoing_side>0)!=(entering==(branch=='reflect')):
                raise Unresolved('outgoing direction disagrees with certified boundary side')
        medium=event.medium_before if branch=='reflect' else event.medium_if_transmitted
        try:
            words=OriginWords.from_point(event.hits[0].triangle.vertices[0],event.point)
        except Unresolved:  # no approximate lane; the exact anchor remains available
            words=None
        return cls(revision,event,outgoing,medium,words)

    def first_event(self,candidates,revision,certified_bonds=frozenset()):
        if revision!=self.revision: raise Unresolved('stale continuation geometry revision')
        candidates=tuple(candidates)
        seen={t.primitive:t for t in candidates}
        if len(seen)!=len(candidates):
            raise Unresolved('duplicate primitive in continuation enumeration')
        for h in self.previous.hits:
            if seen.get(h.triangle.primitive)!=h.triangle:
                raise Unresolved('enumeration lost or changed an incident primitive')
        # In a BVH integration candidate enumeration must remain conservative.
        # This executable model accepts a complete supplied inventory.
        hs=[intersection(self.ray,tri) for tri in candidates]
        return classify(self.ray,hs,occupied=self.medium,previous=self.previous,
                        certified_bonds=certified_bonds)
