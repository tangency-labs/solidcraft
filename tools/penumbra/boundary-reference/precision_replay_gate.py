"""Exact receipt gate for focused native continuation qualification.

The supplied inventory must be independently known complete. This reference
exhausts it, not a production BVH, whole-tile proof, or shader hot path.
"""
from dataclasses import dataclass, field
from fractions import Fraction as Q
import hashlib
import json

from boundary import Triangle, Unresolved, classify, intersection_before
from continuation import Continuation

MAX_TRIANGLES = 100_000


def _digest(obj):
    return hashlib.sha256(json.dumps(obj, separators=(",", ":"), ensure_ascii=True).encode()).hexdigest()


def _v(values):
    return tuple((Q(x).numerator, Q(x).denominator) for x in values)


def _ray_key(ray):
    return _v(ray.origin), _v(ray.direction)


@dataclass(frozen=True)
class Bond:
    """Externally authorized stable primitive pair in this immutable revision."""

    interface: int
    glass: int
    metal: int


@dataclass(frozen=True)
class Snapshot:
    revision: str
    triangles: tuple[Triangle, ...]
    bonds: tuple[Bond, ...] = ()
    fingerprint: str = field(init=False)

    def __post_init__(self):
        if not isinstance(self.revision, str) or not self.revision:
            raise Unresolved("a retained revision is required")
        ts = tuple(sorted(self.triangles, key=lambda x: x.primitive))
        if not 0 < len(ts) <= MAX_TRIANGLES:
            raise Unresolved("precision inventory exceeds the focused replay budget")
        ids = {x.primitive: x for x in ts}
        if len(ts) != len(ids) or any(type(i) is not int or i < 0 for i in ids):
            raise Unresolved("invalid or duplicate retained primitive")
        bindings = tuple(sorted(self.bonds, key=lambda b: (b.interface, b.glass, b.metal)))
        bound = set()
        patch_owners = {}
        for pair in bindings:
            if any(type(x) is not int for x in (pair.interface, pair.glass, pair.metal)) or pair.interface <= 0:
                raise Unresolved("missing interface authority")
            a, b = ids.get(pair.glass), ids.get(pair.metal)
            if a is None or b is None or a.material != "dielectric" or b.material != "opaque":
                raise Unresolved("bond has missing or incompatible material owners")
            if a.owner == b.owner or a.bonded_support != pair.interface or b.bonded_support != pair.interface:
                raise Unresolved("bond has conflicting retained ownership")
            if pair.glass in bound or pair.metal in bound:
                raise Unresolved("primitive has more than one declared mate")
            r = b.vertices[::-1]
            if not any(a.vertices == r[k:] + r[:k] for k in range(3)):
                raise Unresolved("bond is not the same oppositely wound exact facet")
            owners = (a.owner, b.owner)
            if patch_owners.setdefault(pair.interface, owners) != owners:
                raise Unresolved("bond patch changes material owners")
            bound.update((pair.glass, pair.metal))
        if any((t.bonded_support is not None) != (t.primitive in bound) for t in ts):
            raise Unresolved("unmapped bond metadata in retained snapshot")
        data = (
            "penumbra-exact-witness-v1", self.revision,
            tuple((t.primitive, t.owner, t.material, tuple(map(_v, t.vertices)), t.bonded_support) for t in ts),
            tuple((p.interface, p.glass, p.metal) for p in bindings),
        )
        object.__setattr__(self, "triangles", ts)
        object.__setattr__(self, "bonds", bindings)
        object.__setattr__(self, "fingerprint", _digest(data))


@dataclass(frozen=True)
class HitWitness:
    kind: str
    travel: Q
    # Stable IDs and facing together, in ascending primitive order.
    facets: tuple[tuple[int, bool], ...]
    medium_in: int
    medium_if_transmitted: int
    bond: Bond | None = None


@dataclass(frozen=True)
class SampleKey:
    frame: str
    x: int
    y: int
    sample: int
    bounce: int

    def __post_init__(self):
        if not isinstance(self.frame, str) or not self.frame or any(
            type(x) is not int or x < 0 for x in (self.x, self.y, self.sample, self.bounce)
        ):
            raise ValueError("invalid native sample identity")

    def record(self):
        return self.frame, self.x, self.y, self.sample, self.bounce


@dataclass(frozen=True)
class Replay:
    token: str
    expected: HitWitness | None
    ambiguity: str | None = None


def _authority(bond, hits):
    if bond is None:
        return frozenset()
    return frozenset({(bond.interface, frozenset((h.triangle.owner, h.triangle.material) for h in hits))})


def prepare(snapshot, incident, previous, outgoing_direction, branch, *, sample=None, horizon=None):
    """Check prior event reconstruction, then classify the next exact event.

    The incident tape supplies the previous event: this checks reconstruction
    and both sides, not that earlier bounces chose their global first hits.
    Stamp camera/ordinal/bounce identity when comparing live tiled receipts.
    """
    if sample is not None and not isinstance(sample, SampleKey):
        raise ValueError("expected native sample identity")
    cut = None if horizon is None else Q(horizon)
    if cut is not None and cut <= 0:
        raise ValueError("expected positive continuation horizon")
    retained = {x.primitive: x for x in snapshot.triangles}
    if not previous.hits or any(retained.get(h.triangle.primitive) != h.triangle for h in previous.hits):
        raise Unresolved("previous event is no longer in the retained snapshot")
    old_bond = None
    if previous.kind == "bonded-reflection":
        ids = {h.triangle.primitive for h in previous.hits}
        old_bond = next((p for p in snapshot.bonds if {p.glass, p.metal} == ids), None)
        if old_bond is None:
            raise Unresolved("previous contact lacks exact facet authority")
    checked = classify(incident, previous.hits, occupied=previous.medium_before, certified_bonds=_authority(old_bond, previous.hits))
    if checked != previous:
        raise Unresolved("previous event material or facing metadata is inconsistent")
    carry = Continuation.from_hit(incident, previous, outgoing_direction, branch, snapshot.revision)
    prev_ids = tuple(sorted(h.triangle.primitive for h in previous.hits))
    token = _digest(("half-open-v1", snapshot.fingerprint, _ray_key(incident), _ray_key(carry.ray), prev_ids,
                     previous.kind, previous.medium_before, previous.medium_if_transmitted, branch,
                     None if sample is None else sample.record(), None if cut is None else _v((cut,))))
    try:
        all_hits = tuple(intersection_before(carry.ray, t, cut) for t in snapshot.triangles)
        # Other zero hits remain visible to the classifier, even if they look alike.
        forward = tuple(h for h in all_hits if h is not None and h.t > 0)
        nearest = min((h.t for h in forward), default=None)
        on_boundary = tuple(h for h in forward if h.t == nearest)
        ids = frozenset(h.triangle.primitive for h in on_boundary)
        bond = next((b for b in snapshot.bonds if ids == {b.glass, b.metal}), None)
        event = classify(carry.ray, all_hits, occupied=carry.medium, previous=previous,
                         certified_bonds=_authority(bond, on_boundary))
        if event is None:
            if carry.medium:
                return Replay(token, None, "path has no boundary while still occupying a medium")
            return Replay(token, None)
        expected = HitWitness(
            event.kind, event.hits[0].t, tuple((h.triangle.primitive, h.entry) for h in event.hits),
            event.medium_before, event.medium_if_transmitted, bond if event.kind == "bonded-reflection" else None,
        )
        return Replay(token, expected)
    except Unresolved as exc:
        return Replay(token, None, str(exc))


@dataclass(frozen=True)
class Receipt:
    token: str
    status: str
    kind: str | None = None
    facets: tuple[tuple[int, bool], ...] = ()
    travel_interval: tuple[Q, Q] | None = None
    medium_in: int | None = None
    medium_if_transmitted: int | None = None


@dataclass(frozen=True)
class Verdict:
    matched: bool
    safely_refused: bool
    # Staging ordinals, not BVH slots. Remap before executing the GPU lookup.
    contact_probe: tuple[int, int, int, int] | None = None


def qualify(replay, receipt, *, max_interval_width):
    """An unresolved candidate must refuse, never say MISS or commit HIT."""
    if receipt.token != replay.token or receipt.status not in ("hit", "miss", "refused"):
        raise Unresolved("stale or invalid native replay receipt")
    cap = Q(max_interval_width)
    if cap < 0:
        raise ValueError("invalid maximum witness interval width")
    expected = replay.expected
    if receipt.status != "hit" and (receipt.facets or any(v is not None for v in (
        receipt.kind, receipt.travel_interval, receipt.medium_in, receipt.medium_if_transmitted
    ))):
        raise Unresolved("non-hit receipt carried material, primitive or travel metadata")
    if replay.ambiguity is not None:
        if receipt.status != "refused":
            raise Unresolved("native receipt committed an unresolved exact event")
        return Verdict(False, True)
    if receipt.status == "refused":
        return Verdict(False, True)
    if expected is None:
        if receipt.status != "miss":
            raise Unresolved("native receipt invented a hit")
        return Verdict(True, False)
    if (receipt.status != "hit" or receipt.kind != expected.kind or
        tuple(receipt.facets) != expected.facets or
        any(type(i) is not int or type(f) is not bool for i, f in receipt.facets) or
        type(receipt.medium_in) is not int or type(receipt.medium_if_transmitted) is not int or
        receipt.medium_in != expected.medium_in or receipt.medium_if_transmitted != expected.medium_if_transmitted):
        raise Unresolved("native receipt changed exact hit identity, facing or medium")
    if receipt.travel_interval is None or len(receipt.travel_interval) != 2:
        raise Unresolved("native hit is missing its conservative interval")
    try:
        lo, hi = map(Q, receipt.travel_interval)
    except (ValueError, TypeError, OverflowError, ZeroDivisionError) as exc:
        raise Unresolved("invalid native travel enclosure") from exc
    if not (0 < lo <= expected.travel <= hi and hi - lo <= cap):
        raise Unresolved("native hit missed the exact positive travel enclosure")
    probe = None
    if expected.bond is not None:
        probe = (expected.bond.glass, expected.bond.metal, expected.medium_in, 3)
    return Verdict(True, False, probe)
