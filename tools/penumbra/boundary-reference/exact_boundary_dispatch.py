"""Exact CPU dispatcher for native-style bounded packets and retry handoff.

The immutable Snapshot is the independently known-complete retained
inventory (or a proved complete sub-inventory for the ray). Verification
exhausts it. This is diagnostic infrastructure, not production throughput,
a BVH completeness proof, optical shading approval, or a full-tile pass.
"""
from dataclasses import dataclass, field
from fractions import Fraction as Q
import hashlib
import json

from boundary import Event, Ray, Unresolved, classify, intersection_before
from candidate_queue import Bound, decide
from continuation import Continuation
from precision_replay_gate import HitWitness, SampleKey, Snapshot, prepare


@dataclass(frozen=True)
class Context:
    snapshot: Snapshot
    incident: Ray
    previous: Event
    outgoing: tuple
    branch: str
    sample: SampleKey
    horizon: Q | None = None
    token: str = field(init=False)

    def __post_init__(self):
        if not isinstance(self.sample, SampleKey):
            raise ValueError("the native sample stamp is required")
        object.__setattr__(self, "outgoing", Ray(self.previous.point, self.outgoing).direction)
        if self.horizon is not None:
            cut = Q(self.horizon)
            if cut <= 0:
                raise ValueError("the exact horizon must be positive")
            object.__setattr__(self, "horizon", cut)
        v = lambda p: tuple(str(Q(q)) for q in p)
        old = self.previous
        packet_key = (
            "penumbra-boundary-dispatch-v2", self.snapshot.fingerprint, self.sample.record(),
            None if self.horizon is None else str(self.horizon), self.branch,
            v(self.incident.origin), v(self.incident.direction), v(self.outgoing), v(old.point),
            old.kind, old.medium_before, old.medium_if_transmitted,
            tuple(sorted((h.triangle.primitive, str(h.t), v(h.barycentric),
                          str(h.signed_cosine_numerator), v(h.normal)) for h in old.hits)),
        )
        token = hashlib.sha256(json.dumps(packet_key, separators=(",", ":"), ensure_ascii=True).encode()).hexdigest()
        object.__setattr__(self, "token", token)

    def replay(self):
        return prepare(self.snapshot, self.incident, self.previous, self.outgoing, self.branch,
                       sample=self.sample, horizon=self.horizon)

    def transport(self):
        return Continuation.from_hit(self.incident, self.previous, self.outgoing,
                                     self.branch, self.snapshot.revision)


@dataclass(frozen=True)
class FastPacket:
    revision: str
    token: str
    complete: bool
    bounds: tuple[Bound, ...]
    # Explicit native zero claims, validated against the independent exact tape.
    consumed_zero: tuple[int, ...] = ()

    def __post_init__(self):
        object.__setattr__(self, "bounds", tuple(self.bounds))
        object.__setattr__(self, "consumed_zero", tuple(self.consumed_zero))


@dataclass(frozen=True)
class RetryTicket:
    revision: str
    token: str


@dataclass(frozen=True)
class Result:
    # "fast_commit", "exact_commit", "retry_exact", or "refused".
    action: str
    reason: str
    ticket: RetryTicket | None = None
    event: HitWitness | None = None
    # True rational transport point, not the native hit position or biased origin.
    point: tuple[Q, Q, Q] | None = None
    # Staging ordinals. Remap to current reciprocal BVH slots before dispatch.
    bonded_query: tuple[int, int, int, int] | None = None


def _retry(context, reason):
    return Result("retry_exact", reason, RetryTicket(context.snapshot.revision, context.token))


def _commit(replay, carry, action):
    hit = replay.expected
    if replay.ambiguity is not None:
        return Result("refused", replay.ambiguity)
    if hit is None:
        return Result(action, "exact exterior miss")
    b = hit.bond
    query = None if b is None else (b.glass, b.metal, hit.medium_in, 3)
    return Result(action, "qualified first boundary", event=hit,
                  point=carry.ray.at(hit.travel), bonded_query=query)


def _check_bound(bound, tri, ray, horizon):
    try:
        witness = intersection_before(ray, tri, horizon)
    except Unresolved as exc:
        # A coplanar/no-policy candidate owns no positive lower bound.
        if bound.kind == "defer" and bound.lo in (None, Q(0)):
            return
        raise Unresolved("a definite bound pruned an unresolved exact primitive") from exc
    if bound.kind == "miss" and witness is not None:
        raise Unresolved("native miss hid an exact primitive hit")
    if bound.kind == "hit" and (witness is None or
            not bound.lo <= witness.t <= bound.hi or bound.entry != witness.entry):
        raise Unresolved("native hit interval or facing contradicts exact replay")
    if bound.kind == "defer" and bound.lo is not None and witness is not None and bound.lo > witness.t:
        raise Unresolved("native lower bound pruned an exact primitive hit")


def _packet_keyed(packet, retained):
    if type(packet.complete) is not bool:
        raise Unresolved("native packet has no completeness status")
    table = {}
    consumed = set()
    for b in packet.bounds:
        if not isinstance(b, Bound) or type(b.primitive) is not int or b.primitive not in retained or b.primitive in table:
            raise Unresolved("native packet contains duplicate or unknown bounds")
        table[b.primitive] = b
    for p in packet.consumed_zero:
        if type(p) is not int or p not in retained or p in table or p in consumed:
            raise Unresolved("native packet contains duplicate or unknown zero claims")
        consumed.add(p)
    if packet.complete and set(retained) != set(table) | consumed:
        raise Unresolved("complete native packet omitted retained candidate identities")
    return table, consumed


def dispatch(context, packet, *, queue_capacity, max_interval_width):
    """Check a bounded native result; strict single hits alone may fast commit.

    A deliberate incomplete enumeration or exhausted queue obtains an exact
    ticket, not a miss. A malformed receipt or a contradicted bound is not
    papered over by succeeding on a fresh exact retry.
    """
    cap = Q(max_interval_width)
    if type(queue_capacity) is not int or queue_capacity < 0 or cap < 0:
        raise ValueError("invalid native dispatch budget")
    if packet.revision != context.snapshot.revision:
        return Result("refused", "stale native packet revision")
    if packet.token != context.token:
        return Result("refused", "native packet changed ray/sample or retained inventory")
    try:
        retained = {t.primitive: t for t in context.snapshot.triangles}
        table, consumed = _packet_keyed(packet, retained)
        carry = _validate_prior(context, retained)
        previous = {h.triangle.primitive: h.triangle for h in context.previous.hits}
        for p in consumed:
            h = intersection_before(carry.ray, retained[p], context.horizon)
            if previous.get(p) != retained[p] or h is None or h.t != 0:
                raise Unresolved("native zero claim did not name an exact previously owned event")
        for p, bound in table.items():
            _check_bound(bound, retained[p], carry.ray, context.horizon)
        if not packet.complete:
            return _retry(context, "native enumeration intentionally incomplete")
        choice = decide(table.values(), queue_capacity)
        if choice.status in ("refine", "overflow"):
            return _retry(context, "native intervals need exact ordering: " + choice.status)
        replay = context.replay()
        if replay.ambiguity is not None:
            return Result("refused", replay.ambiguity)
        if choice.status == "miss":
            if replay.expected is not None:
                raise Unresolved("native miss contradicted the first exact event")
            return _commit(replay, carry, "fast_commit")
        hit = replay.expected
        p, = choice.candidates
        b = table[p]
        if hit is None or hit.bond is not None or hit.facets != ((p, b.entry),):
            raise Unresolved("single native hit cannot commit this exact event")
        if b.hi - b.lo > cap:
            return _retry(context, "native hit interval exceeds the commit budget")
        return _commit(replay, carry, "fast_commit")
    except Unresolved as exc:
        return Result("refused", str(exc))


def _validate_prior(context, retained):
    prior = context.previous
    ids = {h.triangle.primitive for h in prior.hits}
    if len(ids) != len(prior.hits) or any(retained.get(h.triangle.primitive) != h.triangle for h in prior.hits):
        raise Unresolved("stale previous event primitive")
    bond = next((b for b in context.snapshot.bonds if ids == {b.glass, b.metal}), None)
    authority = frozenset()
    if bond is not None:
        owners = frozenset((retained[i].owner, retained[i].material) for i in ids)
        authority = frozenset({(bond.interface, owners)})
    if classify(context.incident, prior.hits, occupied=prior.medium_before, certified_bonds=authority) != prior:
        raise Unresolved("previous event material or facing metadata is inconsistent")
    return context.transport()


def begin_exact(context):
    """An independently verified previous hit can enter the exact lane directly."""
    try:
        _validate_prior(context, {t.primitive: t for t in context.snapshot.triangles})
        return _retry(context, "reconstruct previous exact event and retrace")
    except Unresolved as exc:
        return Result("refused", str(exc))


def retry_exact(context, ticket, *, exact_budget):
    """Reconstruct and traverse afresh, ignoring every native bound and offset."""
    if type(exact_budget) is not int or exact_budget < 0:
        raise ValueError("invalid exact traversal budget")
    if not isinstance(ticket, RetryTicket) or ticket.revision != context.snapshot.revision:
        return Result("refused", "stale exact retry revision")
    if ticket.token != context.token:
        return Result("refused", "exact retry changed ray/sample or retained inventory")
    # Keep the ticket pending; exhaustion is neither an event nor a miss.
    if len(context.snapshot.triangles) > exact_budget:
        return Result("retry_exact", "exact traversal budget exhausted", ticket)
    try:
        replay = context.replay()
        return _commit(replay, context.transport(), "exact_commit")
    except Unresolved as exc:
        return Result("refused", str(exc))
