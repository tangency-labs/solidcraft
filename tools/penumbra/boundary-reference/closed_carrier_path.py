"""Exact CPU proof for one-sided opaque carriers and camera-tape rewind.

Input shells must already be certified embedded and non-self-intersecting
by geometry preparation. Local closure, connectivity and positive winding
checks below do not replace that certification. This reference neither
changes the native renderer nor authorizes optical bonded/volumetric BSDFs.
"""
from collections import defaultdict
from dataclasses import dataclass
from fractions import Fraction as Q

from boundary import Ray, Triangle, Unresolved, cross, dot, intersection, qvec, sub

LIMIT = 20_000
EDGES = ((0, 1), (1, 2), (2, 0))


def _normal(t):
    a, b, c = t.vertices
    return cross(sub(b, a), sub(c, a))


def _contains(t, p):
    n = _normal(t)
    v = t.vertices
    return dot(n, sub(p, v[0])) == 0 and all(
        dot(n, cross(sub(v[b], v[a]), sub(p, v[a]))) >= 0 for a, b in EDGES
    )


def _connected(graph, seed):
    seen = set()
    todo = [seed]
    while todo:
        i = todo.pop()
        if i not in seen:
            seen.add(i)
            todo.extend(graph[i])
    return seen


@dataclass(frozen=True)
class Carrier:
    owner: int
    facets: tuple[Triangle, ...]

    def __post_init__(self):
        facets = tuple(self.facets)
        if type(self.owner) is not int or self.owner <= 0 or not 4 <= len(facets) <= LIMIT:
            raise Unresolved("unsupported closed carrier inventory")
        ids = {t.primitive for t in facets}
        if len(ids) != len(facets) or any(
            t.material != "opaque" or t.owner != self.owner or t.bonded_support is not None
            or type(t.primitive) is not int or t.primitive < 0 for t in facets
        ):
            raise Unresolved("invalid opaque carrier facet ownership")
        directed = {}
        fans = defaultdict(set)
        for i, t in enumerate(facets):
            for a, b in EDGES:
                u, v = t.vertices[a], t.vertices[b]
                if (u, v) in directed:
                    raise Unresolved("carrier has duplicated directed edges")
                directed[u, v] = i
                fans[u].add(i)
        adj = defaultdict(set)
        fan_adj = defaultdict(lambda: defaultdict(set))
        for (u, v), i in directed.items():
            j = directed.get((v, u))
            if j is None or j == i:
                raise Unresolved("open carrier seam")
            adj[i].add(j)
            fan_adj[u][i].add(j)
            fan_adj[u][j].add(i)
        if len(_connected(adj, 0)) != len(facets):
            raise Unresolved("carrier has multiple shell components")
        for vertex, faces in fans.items():
            conn = fan_adj[vertex]
            if any(len(conn[f]) != 2 for f in faces) or _connected(conn, next(iter(faces))) != faces:
                raise Unresolved("carrier has a non-manifold vertex")
        six_volume = sum(dot(a, cross(b, c)) for a, b, c in (t.vertices for t in facets))
        if six_volume <= 0:
            raise Unresolved("carrier does not have positive outward volume")
        object.__setattr__(self, "facets", tuple(sorted(facets, key=lambda t: t.primitive)))

    def locate(self, point):
        """Boundary, outside or inside via at least two exact crossing votes."""
        point = qvec(point)
        if any(_contains(t, point) for t in self.facets):
            return "boundary"
        votes = []
        # Diverse rational projections; discard grazes / edge hits, not epsilon nudge.
        for n in (1, -2, 3, -5, 7, -11, 13, -17, 19, -23, 29, -31):
            ray = Ray(point, (1, n, n*n))
            try:
                hits = tuple(h for t in self.facets if (h := intersection(ray, t)) is not None)
            except Unresolved:
                continue
            if any(h.t == 0 or min(h.barycentric) <= 0 for h in hits):
                continue
            winding = sum(-1 if h.entry else 1 for h in hits)
            if winding not in (0, 1) or (votes and winding != votes[0]):
                raise Unresolved("carrier winding is inconsistent")
            votes.append(winding)
            if len(votes) == 2:
                return "inside" if winding else "outside"
        raise Unresolved("carrier winding direction is ambiguous")


@dataclass(frozen=True)
class Encounter:
    revision: str
    owner: int
    primitives: tuple[int, ...]
    point: tuple[Q, Q, Q]
    normal: tuple[Q, Q, Q]


@dataclass(frozen=True)
class Scene:
    """Complete certified carrier inventory for the audited opaque path prefix."""

    revision: str
    carriers: tuple[Carrier, ...]

    def __post_init__(self):
        rows = tuple(self.carriers)
        if not isinstance(self.revision, str) or not self.revision or not rows:
            raise Unresolved("carrier scene and revision are required")
        ids = [t.primitive for c in rows for t in c.facets]
        if len(rows) != len({c.owner for c in rows}) or len(ids) != len(set(ids)) or len(ids) > LIMIT:
            raise Unresolved("duplicate or unbounded carrier scene")
        object.__setattr__(self, "carriers", rows)

    def first(self, ray, previous=None):
        """Find the nearest exterior-to-interior contact or fail closed."""
        hits = []
        consumed = []
        if previous is not None and (previous.revision != self.revision or ray.origin != previous.point):
            raise Unresolved("stale previous opaque anchor")
        for c in self.carriers:
            side = c.locate(ray.origin)
            if side == "inside":
                raise Unresolved("incident origin inside opaque carrier")
            if side == "boundary" and (
                previous is None or c.owner != previous.owner or ray.origin != previous.point
            ):
                raise Unresolved("incident origin on unauthorized zero surface")
            if side == "boundary" and dot(previous.normal, ray.direction) <= 0:
                raise Unresolved("previous opaque continuation is not strictly outward")
            for t in c.facets:
                h = intersection(ray, t)
                if h is None:
                    continue
                if h.t == 0:
                    if previous is None or t.primitive not in previous.primitives or c.owner != previous.owner:
                        raise Unresolved("encountered an unconsumed zero surface")
                    if h.entry or any(cross(previous.normal,h.normal)) or dot(previous.normal,h.normal) <= 0:
                        raise Unresolved("recorded opaque anchor changed its outward face")
                    consumed.append(t.primitive)
                    continue
                hits.append(h)
        if previous is not None and tuple(sorted(consumed)) != previous.primitives:
            raise Unresolved("recorded opaque anchor lost an exact zero face")
        if not hits:
            return None
        closest = min(h.t for h in hits)
        at = sorted((h for h in hits if h.t == closest), key=lambda h: h.triangle.primitive)
        normal = at[0].normal
        owner = at[0].triangle.owner
        if any(h.triangle.owner != owner or not h.entry or any(cross(normal, h.normal)) or dot(normal, h.normal) <= 0
               for h in at):
            raise Unresolved("back-facing or ambiguous first opaque encounter")
        return Encounter(self.revision, owner, tuple(h.triangle.primitive for h in at), ray.at(closest), normal)


@dataclass(frozen=True)
class Bounce:
    ordinal: int
    facets: tuple[int, ...]
    incoming: Ray
    outgoing: Ray


@dataclass(frozen=True)
class TapeAudit:
    checked: int
    failure_bounce: int | None
    reasons: tuple[str, ...]
    replay_from: Ray
    previous: Encounter | None

    @property
    def passed(self):
        return self.failure_bounce is None


def audit(scene, *, revision, camera_ray, records):
    """Stop at the earliest bad recorded bounce, retaining its exact predecessor.

    The incident and outgoing records are mathematical (potentially reconstructed
    from two words). Even an outward-biased reassignment is not an exact replay
    anchor: it could skip a separate near surface. A reported failure needs a
    correct refit/retrace, not a guessed direction or position.
    """
    if revision != scene.revision:
        raise Unresolved("stale carrier tape revision")
    current = camera_ray
    previous = None
    checked = 0
    for i, rec in enumerate(records):
        if type(rec.ordinal) is not int or rec.ordinal != i:
            return TapeAudit(i, i, ("missing or reordered camera bounce",), current, previous)
        faults = []
        claimed = tuple(rec.facets)
        if rec.incoming != current:
            faults.append("incoming ray differs from last exact anchor or direction")
            try:
                if any(c.locate(rec.incoming.origin) == "inside" for c in scene.carriers):
                    faults.append("recorded incoming origin inside opaque carrier")
            except Unresolved:
                faults.append("recorded incoming ownership is ambiguous")
        try:
            event = scene.first(current, previous)
        except Unresolved as exc:
            return TapeAudit(i, i, tuple((*faults, str(exc))), current, previous)
        if event is None:
            return TapeAudit(i, i, tuple((*faults, "recorded bounce after exact miss")), current, previous)
        if (len(claimed) != len(set(claimed)) or any(type(p) is not int for p in claimed)
            or tuple(sorted(claimed)) != event.primitives):
            faults.append("recorded primitive set differs from globally first boundary")
        if dot(event.normal, rec.outgoing.direction) <= 0:
            faults.append("recorded outgoing direction is not strictly outward")
        if rec.outgoing.origin != event.point:
            faults.append("recorded outgoing origin differs from the exact boundary anchor")
        try:
            for c in scene.carriers:
                side = c.locate(rec.outgoing.origin)
                if side == "inside":
                    faults.append("recorded outgoing origin inside opaque carrier")
                    break
                if side == "boundary" and (c.owner != event.owner or rec.outgoing.origin != event.point):
                    faults.append("recorded outgoing origin on another or unauthorized boundary")
                    break
        except Unresolved:
            faults.append("recorded outgoing ownership is ambiguous")
        if faults:
            return TapeAudit(i, i, tuple(faults), current, previous)
        current = Ray(event.point, rec.outgoing.direction)
        previous = event
        checked += 1
    return TapeAudit(checked, None, (), current, previous)
