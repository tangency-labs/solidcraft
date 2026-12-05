"""Geometry-side admission for an owned exact glass exit.

This is a CPU qualification helper. The received shader Ray is an
observation, not a certificate. Only checked camera history can authorize
a source. A bounded nonrepresentable anchor is useful for diagnostics but
must not be installed by an executor that cannot carry its enclosure.
"""
from dataclasses import dataclass
from fractions import Fraction

from boundary import Ray, Unresolved
from continuation import Continuation, OriginWords
from transport_history import replay_packed


@dataclass(frozen=True)
class OwnedExit:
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
            raise Unresolved("the legacy hit lane cannot represent the exact exit")
        return float(self.travel.hi[0])


def certify_owned_exit(snapshot, camera, prefix, retained, owner, *, candidate_limit=8192):
    if not isinstance(retained, Ray):
        raise TypeError("expected retained shader ray")
    prefix = tuple(prefix)
    if not prefix or prefix[-1].outgoing is None:
        raise Unresolved("the exit requires a proved source and outgoing direction")
    history = replay_packed(camera, prefix, snapshot, candidate_limit=candidate_limit)
    if history.failure_step is not None:
        raise Unresolved(f"source history failed at {history.failure_step}: {history.reason}")
    step, source = prefix[-1], history.events[-1]
    incoming = camera if len(prefix) == 1 else Ray(history.events[-2].point, prefix[-2].outgoing)
    carry = Continuation.from_hit(incoming, source, step.outgoing, step.branch, snapshot.revision)
    if carry.medium <= 0 or owner != carry.medium or retained.direction != carry.ray.direction:
        raise Unresolved("retained direction or medium disagrees with certified source")
    event = snapshot.first_event(carry.ray, continuation=carry,
                                 max_candidates=candidate_limit).event
    if (event is None or event.kind != "glass-exit" or len(source.hits) != 1
            or len(event.hits) != 1 or event.medium_before != carry.medium):
        raise Unresolved("no unique exit of the occupied medium")
    hit = event.hits[0]
    if hit.t <= 0:
        raise Unresolved("exit is not forward of the certified source")
    zero = (Fraction(0),) * 3
    return OwnedExit(snapshot.revision, source.hits[0].triangle.primitive,
                     hit.triangle.primitive, carry.medium,
                     OriginWords.from_point(zero, carry.ray.origin),
                     OriginWords.from_point(zero, event.point),
                     OriginWords.from_point(zero, (hit.t, 0, 0)),
                     retained.origin == carry.ray.origin)
