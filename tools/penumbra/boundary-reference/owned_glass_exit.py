"""Geometry-side admission for owned exact glass boundary handoffs.

This is a CPU qualification helper. The received shader Ray is an
observation, not a certificate. Only checked camera history can authorize
a source. A bounded nonrepresentable anchor is useful for diagnostics but
must not be installed by an executor that cannot carry its enclosure.
"""
from dataclasses import dataclass
from fractions import Fraction
import struct

from boundary import Event, Hit, Ray, Unresolved
from continuation import Continuation, OriginWords
from transport_history import replay_packed


@dataclass(frozen=True)
class OwnedIntersection:
    revision: str
    source: int
    primitive: int
    owner: int
    origin: OriginWords
    endpoint: OriginWords
    travel: OriginWords
    native_origin_matches: bool

    def exact_legacy_distance(self):
        """Safe for the narrow diagnostic which accepts just f32 travel.

        This does not certify legacy shading reconstruction for arbitrary
        directions or positions. The caller must separately check that
        rebuilding the hit in its shader preserves the certified point.
        """
        if (not self.native_origin_matches or any(self.origin.radius) or
                any(self.endpoint.radius) or any(self.travel.radius) or self.travel.lo[0]):
            raise Unresolved("the legacy hit lane cannot represent the exact intersection")
        return float(self.travel.hi[0])


def _owned_start(snapshot, camera, prefix, retained, owner, candidate_limit):
    if not isinstance(retained, Ray):
        raise TypeError("expected retained shader ray")
    prefix = tuple(prefix)
    if not prefix or prefix[-1].outgoing is None:
        raise Unresolved("the handoff requires a proved source and outgoing direction")
    history = replay_packed(camera, prefix, snapshot, candidate_limit=candidate_limit)
    if history.failure_step is not None:
        raise Unresolved(f"source history failed at {history.failure_step}: {history.reason}")
    step, source = prefix[-1], history.events[-1]
    incoming = camera if len(prefix) == 1 else Ray(history.events[-2].point, prefix[-2].outgoing)
    carry = Continuation.from_hit(incoming, source, step.outgoing, step.branch, snapshot.revision)
    if carry.medium <= 0 or owner != carry.medium or retained.direction != carry.ray.direction:
        raise Unresolved("retained direction or medium disagrees with certified source")
    if len(source.hits) != 1:
        raise Unresolved("the previous face is not uniquely owned")
    return carry, source


def certify_owned_exit(snapshot, camera, prefix, retained, owner, *, candidate_limit=8192):
    carry, source = _owned_start(snapshot, camera, prefix, retained, owner, candidate_limit)
    event = snapshot.first_event(carry.ray, continuation=carry,
                                 max_candidates=candidate_limit).event
    if (event is None or event.kind != "glass-exit" or len(source.hits) != 1
            or len(event.hits) != 1 or event.medium_before != carry.medium):
        raise Unresolved("no unique exit of the occupied medium")
    hit = event.hits[0]
    if hit.t <= 0:
        raise Unresolved("exit is not forward of the certified source")
    zero = (Fraction(0),) * 3
    return OwnedIntersection(snapshot.revision, source.hits[0].triangle.primitive,
                     hit.triangle.primitive, carry.medium,
                     OriginWords.from_point(zero, carry.ray.origin),
                     OriginWords.from_point(zero, event.point),
                     OriginWords.from_point(zero, (hit.t, 0, 0)),
                     retained.origin == carry.ray.origin)


@dataclass(frozen=True)
class OwnedAbsorption:
    # Only the explicitly nominated zero-return fixture material may use
    # this certificate; it never grants an ordinary surface BSDF.
    intersection: OwnedIntersection
    physical_distance_mm: float
    incident: Ray
    hit: Hit


def certify_owned_absorption(snapshot, camera, prefix, retained, owner, absorber, *, candidate_limit=8192):
    from optical_medium_distance import distance_words

    carry, source = _owned_start(snapshot, camera, prefix, retained, owner, candidate_limit)
    visibility = snapshot.finite_visibility(carry.ray, end=2**20, continuation=carry,
                                            max_candidates=candidate_limit)
    blockers = visibility.blocker
    if (visibility.state != "opaque-blocked" or len(blockers) != 1
            or blockers[0].triangle.primitive != absorber):
        raise Unresolved("no unique front-facing nominated absorber before glass exit")
    hit = blockers[0]
    if hit.t <= 0 or hit.triangle.owner == carry.medium:
        raise Unresolved("absorber is not a distinct forward event")
    zero = (Fraction(0),) * 3
    endpoint = tuple(x + hit.t * d for x,d in zip(carry.ray.origin, carry.ray.direction, strict=True))
    proof = OwnedIntersection(snapshot.revision, source.hits[0].triangle.primitive,
                      absorber, carry.medium, OriginWords.from_point(zero, carry.ray.origin),
                      OriginWords.from_point(zero, endpoint),
                      OriginWords.from_point(zero, (hit.t, 0, 0)), retained.origin == carry.ray.origin)
    _,_,word = distance_words(carry.ray, hit.t, hit.t)
    mm = struct.unpack("<f",struct.pack("<I",word))[0]
    return OwnedAbsorption(proof, mm, carry.ray, hit)



@dataclass(frozen=True)
class OwnedReturnWitness:
    revision: str
    incident: Ray
    event: Event


def certify_reflected_exit(snapshot, support, retained, *, candidate_limit=8192, retain_event=False):
    """Continue from a uniquely proved support, consuming only its exact zero.

    Diagnostic callers obtain support with certify_owned_absorption before
    sampling the controlled mirror. The immutable snapshot still supplies all
    candidate and source identities; this does not extend ordinary admission.
    """
    from optical_medium_distance import distance_words

    prior = support.intersection
    hit = support.hit
    if (prior.revision != snapshot.revision or hit.triangle.primitive != prior.primitive
            or hit.triangle.material != "opaque" or not hit.entry or not hit.t > 0
            or not prior.owner or hit.triangle.owner == prior.owner):
        raise Unresolved("stale or invalid certified support")
    point = support.incident.at(hit.t)
    zero = (Fraction(0),) * 3
    if OriginWords.from_point(zero, point) != prior.endpoint:
        raise Unresolved("support hit anchor changed")
    if any(not low <= v <= high for v,(low,high) in
           zip(retained.origin, prior.endpoint.enclose(), strict=True)):
        raise Unresolved("observed reflected origin is outside the support enclosure")
    contact = Event("qualified-support-reflection", (hit,), point, prior.owner, prior.owner)
    carry = Continuation.from_hit(support.incident,contact,retained.direction,"reflect",snapshot.revision)
    first = snapshot.first_event(carry.ray,continuation=carry,max_candidates=candidate_limit).event
    if (first is None or first.kind != "glass-exit" or len(first.hits) != 1
            or first.medium_before != prior.owner or first.medium_if_transmitted != 0):
        raise Unresolved("reflected ray does not first reach a unique owner exit")
    target = first.hits[0]
    if target.t <= 0 or target.triangle == hit.triangle:
        raise Unresolved("support zero cannot be reused as a positive exit")
    exact = OwnedIntersection(snapshot.revision,prior.primitive,target.triangle.primitive,prior.owner,
                              prior.endpoint,OriginWords.from_point(zero,first.point),
                              OriginWords.from_point(zero,(target.t,0,0)),point==retained.origin)
    _,_,word = distance_words(carry.ray,target.t,target.t)
    mm = struct.unpack("<f",struct.pack("<I",word))[0]
    return (exact, mm, OwnedReturnWitness(snapshot.revision, carry.ray, first)) if retain_event else (exact, mm)


def certify_after_internal_reflection(snapshot, previous, retained, owner, support_owner,
                                       *, candidate_limit=8192):
    """Prove the next event from the exact previous owner boundary, not the
    rounded GPU origin. The previous witness comes from certify_reflected_exit.
    """
    from optical_medium_distance import distance_words

    if not isinstance(previous, OwnedReturnWitness) or previous.revision != snapshot.revision:
        raise Unresolved("the previous return belongs to a different geometry capture")
    incident, source = previous.incident, previous.event
    if (source.kind != "glass-exit" or source.medium_before != owner or
            len(source.hits) != 1 or source.hits[0].triangle.owner != owner or
            owner <= 0 or support_owner <= 0 or owner == support_owner):
        raise Unresolved("the previous event is not a unique owned glass boundary")
    zero = (Fraction(0),) * 3
    anchor = OriginWords.from_point(zero, source.point)
    if any(not low <= point <= high for point, (low, high) in
           zip(retained.origin, anchor.enclose(), strict=True)):
        raise Unresolved("the reflected origin disagrees with the exact previous boundary")
    continuation = Continuation.from_hit(incident, source, retained.direction, "reflect",
                                         snapshot.revision)
    if continuation.medium != owner:
        raise Unresolved("glass reflection changed the occupied medium")
    incident = continuation.ray
    visible = snapshot.finite_visibility(incident, end=2**20, continuation=continuation,
                                         max_candidates=candidate_limit)
    if visible.state == "opaque-blocked" and len(visible.blocker) == 1:
        target = visible.blocker[0]
        if target.triangle.owner != support_owner or not target.entry:
            raise Unresolved("the next opaque hit is not the nominated conductor")
        endpoint = incident.at(target.t)
        mode = 6
    else:
        event = visible.event
        if (event is None or event.kind != "glass-exit" or len(event.hits) != 1 or
                event.medium_before != owner or event.medium_if_transmitted != 0):
            raise Unresolved("the next event is not a unique exit of the occupied glass")
        target = event.hits[0]
        endpoint = event.point
        mode = 5
    if target.t <= 0 or target.triangle == source.hits[0].triangle:
        raise Unresolved("a consumed zero cannot become a positive optical leg")
    proof = OwnedIntersection(
        snapshot.revision, source.hits[0].triangle.primitive, target.triangle.primitive,
        owner, anchor, OriginWords.from_point(zero, endpoint),
        OriginWords.from_point(zero, (target.t, 0, 0)), retained.origin == source.point,
    )
    _, _, word = distance_words(incident, target.t, target.t)
    mm = struct.unpack("<f",struct.pack("<I",word))[0]
    witness = (OwnedAbsorption(proof, mm, incident, target) if mode == 6 else
               OwnedReturnWitness(snapshot.revision, incident, event))
    return proof, mm, mode, witness
