"""Portable diagnostic glue: an exact source receipt cannot be swapped at reentry."""
from dataclasses import dataclass
import hashlib
import json

from boundary import Unresolved, classify, intersection
from exact_boundary_dispatch import Context, Result, dispatch, retry_exact
from exact_source_token import authorize, prove


@dataclass(frozen=True)
class QueueTicket:
    capture: str
    retry: object


def _capture(snapshot, camera, sample, history, receipt, horizon, width):
    """Build the continuation only from a proved whole camera prefix."""
    history = tuple(history)
    if not history:
        raise Unresolved("missing source history")
    source = authorize(snapshot, camera, sample, history, receipt, history[-1].facets,
                       max_arrival_width=width)
    prior = None
    if len(history) > 1:
        prior = prove(snapshot, camera, sample, history[:-1], max_arrival_width=width)
    incoming = camera if prior is None else prior.ray
    # The source was already proven under the previous medium and zero group.
    # Reconstruct the same final incident event from exactly its primitives
    # and phase; no GPU-provided point, normal, or face list enters the Context.
    triangles = tuple(t for t in snapshot.triangles if t.primitive in source.source_ids)
    owners = frozenset((t.owner, t.material) for t in triangles)
    bond = next((b for b in snapshot.bonds if {b.glass, b.metal} == set(source.source_ids)), None)
    authority = frozenset() if bond is None else frozenset({(bond.interface, owners)})
    event = classify(incoming, tuple(intersection(incoming,t) for t in triangles),
                     occupied=0 if prior is None else prior.medium, certified_bonds=authority)
    context = Context(snapshot, incoming, event, source.ray.direction, history[-1].branch,
                      source.sample, horizon)
    stamp = hashlib.sha256(json.dumps(("source-queue-bridge-v1", source.digest, context.token),
                                      separators=(",", ":")).encode("ascii")).hexdigest()
    return context, stamp


def submit(snapshot, camera, sample, history, source, horizon, packet_for_context,
           *, arrival_width=None, interval_width, queue_capacity):
    """Validate bounded result, return immutable queue ticket only for a valid defer."""
    try:
        context, stamp = _capture(snapshot, camera, sample, history, source, horizon, arrival_width)
    except Unresolved as exc:
        return Result("refused", str(exc)), None
    # Tests may bind against this independently constructed context; a native
    # capture would supply a recorded packet verbatim instead.
    packet = packet_for_context(context)
    result = dispatch(context, packet, queue_capacity=queue_capacity, max_interval_width=interval_width)
    return result, None if result.ticket is None else QueueTicket(stamp, result.ticket)


def reenter(snapshot, camera, sample, history, source, horizon, queued, *,
            arrival_width=None, exact_budget):
    """Verify unchanged source lineage and horizon before redoing exact work."""
    try:
        context, stamp = _capture(snapshot, camera, sample, history, source, horizon, arrival_width)
        if type(queued) is not QueueTicket or queued.capture != stamp:
            raise Unresolved("queued source or continuation scope changed")
        return retry_exact(context, queued.retry, exact_budget=exact_budget)
    except Unresolved as exc:
        return Result("refused", str(exc))
