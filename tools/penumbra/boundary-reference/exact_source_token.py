"""Diagnostic exact source receipt: prove the complete transport prefix first.

The receipt is content-addressed, not signed. Verify against the trusted
immutable scene and camera/sample prefix; a digest alone grants no authority.
"""
from dataclasses import dataclass
from fractions import Fraction as Q
import hashlib
import json

from boundary import Ray, Unresolved, classify, intersection
from continuation import Continuation
from precision_replay_gate import SampleKey, Snapshot


@dataclass(frozen=True)
class Arrival:
    """Stored conservative parameter bracket, measured on the incident ray."""
    lower: Q
    upper: Q
    end: Q | None = None

    def exact_fields(self):
        try:
            if any(type(n) is bool for n in (self.lower, self.upper, self.end)):
                raise TypeError("boolean bound")
            return Q(self.lower), Q(self.upper), None if self.end is None else Q(self.end)
        except (ValueError, TypeError, OverflowError, ZeroDivisionError) as exc:
            raise Unresolved("stored arrival bounds must be finite rational values") from exc


@dataclass(frozen=True)
class Scatter:
    sample: SampleKey
    facets: tuple[int, ...]
    direction: tuple
    branch: str
    medium: int
    arrival: Arrival | None = None


@dataclass(frozen=True)
class SourceToken:
    digest: str
    source_ids: tuple[int, ...]
    sample: SampleKey
    ray: Ray
    medium: int


def _ray_key(ray):
    return [list(map(str, key)) for key in (ray.origin, ray.direction)]


def _event(snapshot, ray, previous, occupied):
    hits = [h for facet in snapshot.triangles if (h := intersection(ray, facet)) is not None]
    first = min((h.t for h in hits if h.t > 0), default=None)
    nearest = {h.triangle.primitive: h.triangle for h in hits if h.t == first}
    bond = next((b for b in snapshot.bonds if {b.glass, b.metal} == set(nearest)), None)
    authority = frozenset() if bond is None else frozenset({
        (bond.interface, frozenset((t.owner, t.material) for t in nearest.values()))})
    event = classify(ray, hits, occupied=occupied, previous=previous, certified_bonds=authority)
    if event is None or event.hits[0].t <= 0:
        raise Unresolved("source is not a strictly positive first incident event")
    return event


def prove(snapshot, camera, sample, history, *, max_arrival_width=None):
    """Reconstruct every first event before minting the final zero-skip receipt."""
    if not isinstance(snapshot, Snapshot) or not isinstance(camera, Ray) or not isinstance(sample, SampleKey):
        raise Unresolved("missing trusted source context")
    cap = None
    if max_arrival_width is not None:
        cap, _, _ = Arrival(max_arrival_width, 0).exact_fields()
        if cap < 0:
            raise Unresolved("negative arrival width policy")
    history = tuple(history)
    if not history or sample.bounce != 0 or len(history)*len(snapshot.triangles) > 100_000:
        raise Unresolved("missing camera prefix or whole-inventory proof budget exhausted")
    ray, previous, medium = camera, None, 0
    ext = []
    for i, scatter in enumerate(history):
        if not isinstance(scatter, Scatter) or not isinstance(scatter.sample, SampleKey):
            raise Unresolved("missing stamped source scatter")
        if scatter.sample.record() != (*sample.record()[:4], i):
            raise Unresolved("source scatter changed frame, pixel, sample or bounce")
        event = _event(snapshot, ray, previous, medium)
        ids = tuple(h.triangle.primitive for h in event.hits)
        if (type(scatter.facets) is not tuple or any(type(p) is not int for p in scatter.facets)
                or scatter.facets != ids):
            raise Unresolved("reported source differs from globally first facet group")
        if scatter.branch not in ("reflect", "transmit"):
            raise Unresolved("unsupported source scatter branch")
        c = Continuation.from_hit(ray, event, scatter.direction, scatter.branch, snapshot.revision)
        if type(scatter.medium) is not int or scatter.medium != c.medium:
            raise Unresolved("reported outgoing medium disagrees with exact continuation")
        travel = event.hits[0].t
        bracket = None
        if cap is not None or scatter.arrival is not None:
            if type(scatter.arrival) is not Arrival or cap is None:
                raise Unresolved("stored arrival requires a bracket per bounce and trusted width policy")
            lo, hi, end = scatter.arrival.exact_fields()
            if not (0 < lo <= travel <= hi):
                raise Unresolved("stored arrival does not enclose exact positive travel")
            if hi-lo > cap:
                raise Unresolved("stored arrival is wider than trusted policy")
            if end is not None and not hi < end:
                raise Unresolved("stored arrival cannot prove the exclusive end")
            bracket = tuple(None if n is None else str(n) for n in (lo, hi, end))
        ext.append((scatter.sample.record(), ids, event.kind, str(travel),
                    scatter.branch, _ray_key(c.ray), c.medium, bracket))
        ray, previous, medium = c.ray, event, c.medium
    payload = ("penumbra-zero-source-v2", snapshot.fingerprint, _ray_key(camera),
               None if cap is None else str(cap), ext)
    digest = hashlib.sha256(json.dumps(payload, separators=(",", ":")).encode("ascii")).hexdigest()
    return SourceToken(digest, ids, history[-1].sample, ray, medium)


def authorize(snapshot, camera, sample, history, receipt, consumed_zero, *, max_arrival_width=None):
    """Reprove context and accept only the complete exact source group as consumed."""
    expected = prove(snapshot, camera, sample, history, max_arrival_width=max_arrival_width)
    if (type(receipt) is not SourceToken or type(receipt.medium) is not int
            or type(receipt.source_ids) is not tuple
            or any(type(p) is not int for p in receipt.source_ids) or receipt != expected):
        raise Unresolved("stale or forged source receipt")
    consumed = tuple(consumed_zero)
    if any(type(p) is not int for p in consumed) or tuple(sorted(consumed)) != expected.source_ids:
        raise Unresolved("zero claim differs from proven source group")
    previous = []
    for tri in snapshot.triangles:
        hit = intersection(expected.ray, tri, t_max=0)
        if hit is not None:
            previous.append(tri.primitive)
    if tuple(previous) != expected.source_ids:
        raise Unresolved("outgoing ray has an unowned or missing exact zero")
    return expected
