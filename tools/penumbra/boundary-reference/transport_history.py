"""Replay a recorded direction chain with exact incident origins and ownership.

The caller supplies an independently complete, immutable scene inventory.
Directions are observed inputs; this does not recompute optical scattering,
certify a BVH enumerator, or replace a runtime intersection path.
"""
from dataclasses import dataclass

from boundary import Ray, Unresolved, classify, intersection
from continuation import Continuation


@dataclass(frozen=True)
class Step:
    expected_facets: tuple
    # A missing branch means stop at the diagnosed incident event.
    branch: str | None = None
    outgoing: tuple | None = None

    def __post_init__(self):
        ids = tuple(self.expected_facets)
        if not ids or any(type(i) is not int or i < 0 for i in ids) or len(set(ids)) != len(ids):
            raise ValueError("expected distinct nonnegative facet IDs")
        if ((self.branch is None) != (self.outgoing is None) or
                self.branch not in (None, "reflect", "transmit")):
            raise ValueError("a continuation requires a supported branch and outgoing direction")
        object.__setattr__(self, "expected_facets", tuple(sorted(ids)))


@dataclass(frozen=True)
class History:
    events: tuple
    failure_step: int | None
    reason: str | None


def replay(incident, steps, inventory, revision, *, certified_bonds=frozenset()):
    inventory = tuple(inventory)
    if not inventory:
        raise ValueError("missing retained inventory")
    if len({t.primitive for t in inventory}) != len(inventory):
        raise Unresolved("duplicate primitive in retained inventory")

    def first(ray, carry):
        if carry is not None:
            return carry.first_event(inventory, revision, certified_bonds)
        event = classify(ray, [intersection(ray, t) for t in inventory],
                         certified_bonds=certified_bonds)
        if event is not None and not event.hits[0].t:
            raise Unresolved("initial ray touches an unowned boundary")
        return event

    return _replay(incident, steps, revision, first)


def replay_packed(incident, steps, snapshot, *, candidate_limit=8192):
    """Prove a captured prefix over the complete packed BVH, not face hints.

    Finite capacity is per incident query. Refusal preserves only the
    already-proved prefix; it never becomes a miss or authorizes a suffix.
    """
    from certified_bvh import CertifiedBvh
    if not isinstance(snapshot, CertifiedBvh):
        raise TypeError("expected certified immutable packed geometry")

    def first(ray, carry):
        return snapshot.first_event(ray, continuation=carry,
                                    max_candidates=candidate_limit).event

    return _replay(incident, steps, snapshot.revision, first)


def _replay(incident, steps, revision, first):
    if not isinstance(incident, Ray):
        raise TypeError("expected an exact incident ray")
    steps = tuple(steps)
    if not steps:
        raise ValueError("missing recorded steps")
    if any(not isinstance(s, Step) for s in steps) or any(s.branch is None for s in steps[:-1]):
        raise ValueError("only the final step may stop at its hit")
    carry = None
    ray = incident
    committed = []
    for i, step in enumerate(steps):
        try:
            event = first(ray, carry)
            if event is None:
                raise Unresolved("recorded hit is an exact miss")
            if tuple(h.triangle.primitive for h in event.hits) != step.expected_facets:
                raise Unresolved("recorded facets are not the first exact event")
            next_ray = None if step.branch is None else Continuation.from_hit(
                ray, event, step.outgoing, step.branch, revision
            )
            committed.append(event)
            if next_ray is not None:
                carry, ray = next_ray, next_ray.ray
        except Unresolved as error:
            return History(tuple(committed), i, str(error))
    return History(tuple(committed), None, None)
