"""Diagnostic exact source receipt: prove the complete transport prefix first.

The receipt is content-addressed, not signed. Verify against the trusted
immutable scene and camera/sample prefix; a digest alone grants no authority.
"""
from dataclasses import dataclass
import hashlib
import json

from boundary import Ray, Unresolved, classify, intersection
from continuation import Continuation
from precision_replay_gate import SampleKey, Snapshot


@dataclass(frozen=True)
class Scatter:
    sample: SampleKey
    facets: tuple[int, ...]
    direction: tuple
    branch: str
    medium: int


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


def prove(snapshot, camera, sample, history):
    """Reconstruct every first event before minting the final zero-skip receipt."""
    if not isinstance(snapshot, Snapshot) or not isinstance(camera, Ray) or not isinstance(sample, SampleKey):
        raise Unresolved("missing trusted source context")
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
        ext.append((scatter.sample.record(), ids, event.kind, str(event.hits[0].t),
                    scatter.branch, _ray_key(c.ray), c.medium))
        ray, previous, medium = c.ray, event, c.medium
    payload = ("penumbra-zero-source-v1", snapshot.fingerprint, _ray_key(camera), ext)
    digest = hashlib.sha256(json.dumps(payload, separators=(",", ":")).encode("ascii")).hexdigest()
    return SourceToken(digest, ids, history[-1].sample, ray, medium)


def authorize(snapshot, camera, sample, history, receipt, consumed_zero):
    """Reprove context and accept only the complete exact source group as consumed."""
    expected = prove(snapshot, camera, sample, history)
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
