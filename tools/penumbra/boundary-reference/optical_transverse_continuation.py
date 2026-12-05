"""Offline transverse opaque-in-dielectric continuation for certified boxes.

The immutable input must be the whole intentionally narrow two-solid scene.
A transverse hit is distinct from a bonded face or a coincident boundary.
"""
from collections import defaultdict
from dataclasses import dataclass
from fractions import Fraction

from boundary import Unresolved, classify, intersection
from box_contact import certify_box, classify_pair
from continuation import Continuation


@dataclass(frozen=True)
class Leg:
    kind: str
    owner: int
    distance_parameter: Fraction
    medium_before: int
    medium_after_reflection: int


def _open_interval(ray, solid):
    near, far = None, None
    for o, d, lo, hi in zip(ray.origin, ray.direction, solid.lo, solid.hi):
        if not d:
            if not lo < o < hi:
                return None
            continue
        a, b = sorted(((lo-o)/d, (hi-o)/d))
        near = a if near is None else max(a, near)
        far = b if far is None else min(b, far)
    return (near, far) if near < far else None


def first_transverse_leg(inventory, revision, incident, outgoing, expected_glass, expected_support):
    """Prove first transmitted leg after exact front entry from certified air.

    Directions are exact retained vectors; no epsilon offset or normalized
    distance is inferred. A supported reflection keeps the dielectric medium.
    """
    triangles = tuple(inventory)
    if len({t.primitive for t in triangles}) != len(triangles):
        raise Unresolved("duplicate primitive in immutable scene")
    groups = defaultdict(list)
    for t in triangles:
        groups[t.owner].append(t)
    if len(groups) != 2 or set(groups) != {expected_glass, expected_support}:
        raise Unresolved("immutable scene must contain the two named owners")
    glass, metal = (certify_box(groups[owner], revision)
                    for owner in (expected_glass, expected_support))
    if (glass.material, metal.material) != ("dielectric", "opaque"):
        raise Unresolved("wrong owner roles")
    if classify_pair(glass, metal).kind != "volume-overlap":
        raise Unresolved("scene is not a transverse volume overlap")
    if any(all(lo <= p <= hi for p, lo, hi in zip(incident.origin, box.lo, box.hi))
           for box in (glass, metal)):
        raise Unresolved("incident origin is not certified air")
    hits = [intersection(incident, t) for t in triangles]
    event = classify(incident, hits)
    if event is None or event.kind != "glass-entry" or event.medium_if_transmitted != expected_glass:
        raise Unresolved("no independently certified prior glass entry")
    previous = Continuation.from_hit(incident, event, outgoing, "transmit", revision)
    if previous.medium != glass.owner:
        raise Unresolved("wrong active medium")
    ray = previous.ray
    g, m = _open_interval(ray, glass), _open_interval(ray, metal)
    if g is None or g[0] != 0:
        raise Unresolved("outgoing leg does not start on the glass interior side")
    if m is not None and m[0] <= 0 < m[1]:
        raise Unresolved("outgoing leg starts in opaque support")
    consumed = {h.triangle for h in event.hits}
    next_hits = []
    for t in triangles:
        h = intersection(ray, t)
        if h is None or (h.t == 0 and t in consumed):
            continue
        if h.t == 0:
            raise Unresolved("unconsumed interface at continuation origin")
        next_hits.append(h)
    if not next_hits:
        raise Unresolved("closed glass has no outgoing boundary")
    tmin = min(h.t for h in next_hits)
    nearest = [h for h in next_hits if h.t == tmin]
    owners = {h.triangle.owner for h in nearest}
    if len(owners) != 1 or (m is not None and m[0] == g[1] == tmin):
        raise Unresolved("tied optical crossing and glass exit")
    first = nearest[0]
    if any(h.normal != first.normal or h.entry != first.entry for h in nearest):
        raise Unresolved("nonunique edge facing at next boundary")
    if owners == {glass.owner} and not first.entry and tmin == g[1]:
        return Leg("glass-exit", glass.owner, tmin, glass.owner, glass.owner)
    if owners == {metal.owner} and first.entry and m is not None and tmin == m[0] < g[1]:
        return Leg("opaque-in-glass", metal.owner, tmin, glass.owner, glass.owner)
    raise Unresolved("triangle hit does not certify a unique transverse event")
