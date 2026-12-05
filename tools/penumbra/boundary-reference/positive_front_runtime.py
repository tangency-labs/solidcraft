"""Opt-in CPU/software-Vulkan safety slice for closed opaque front encounters.

This accepts the live enclosed-triangle probe's bounded records and routes
uncertain shared-edge/positive-t candidates to an independent exact CPU
walk. The inventory supplied by the preceding geometry stage must already
be an embedded closed opaque scene. The slice visits every facet, shades
nothing, and does not change the production renderer or issue tile receipts.
"""
from dataclasses import dataclass, field
from fractions import Fraction as Q
import hashlib
import json
import math
import os
from pathlib import Path
import struct
import subprocess

from boundary import Ray, Unresolved, f32
from candidate_queue import Bound, decide
from closed_carrier_path import Encounter, Scene
from continuation import OriginWords
from precision_replay_gate import SampleKey

READOUT = struct.Struct("<4f")
ROW = struct.Struct("<4f")
MAX_ROWS = 10_000


def _coordinate(q):
    try:
        f = f32(q)
    except (OverflowError, struct.error) as exc:
        raise Unresolved("input coordinate is outside the finite binary32 lane") from exc
    if not math.isfinite(f) or Q(f) != q:
        raise Unresolved("input coordinate is not an exact retained binary32 word")
    return f


@dataclass(frozen=True)
class Capture:
    scene: Scene
    ray: Ray
    words: OriginWords
    sample: SampleKey
    previous: Encounter | None = None
    # Match the native upper segment contract (t < end), without a lower EPS.
    end: Q | None = None
    ids: tuple[int, ...] = field(init=False)
    payload: bytes | None = field(init=False)
    key: str = field(init=False)

    def __post_init__(self):
        if not isinstance(self.sample, SampleKey):
            raise Unresolved("closed-carrier ray requires a captured sample identity")
        if self.end is not None:
            try:
                end = Q(self.end)
            except (TypeError, ValueError, OverflowError, ZeroDivisionError) as exc:
                raise Unresolved("closed-carrier segment end is not a finite retained value") from exc
            if end <= 0:
                raise Unresolved("closed-carrier segment end must be positive")
            object.__setattr__(self, "end", end)
        if not all(lo <= x <= hi for (lo, hi), x in zip(self.words.enclose(), self.ray.origin, strict=True)):
            raise Unresolved("retained origin words do not contain the exact transport anchor")
        facets = tuple(t for body in self.scene.carriers for t in body.facets)
        object.__setattr__(self, "ids", tuple(t.primitive for t in facets))
        key = (
            "penumbra-positive-front-2",
            self.scene.revision, self.sample.record(), None if self.end is None else str(self.end),
            tuple(map(str, self.ray.origin)),
            tuple(map(str, self.ray.direction)),
            tuple(tuple(map(str, v)) for v in (self.words.base, self.words.hi, self.words.lo, self.words.radius)),
            tuple((t.primitive, t.owner, tuple(tuple(map(str, p)) for p in t.vertices)) for t in facets),
            None if self.previous is None else (
                self.previous.revision, self.previous.owner, self.previous.primitives,
                tuple(map(str, self.previous.point)), tuple(map(str, self.previous.normal)),
            ),
        )
        object.__setattr__(self, "key", hashlib.sha256(json.dumps(key, separators=(",", ":")).encode()).hexdigest())
        try:
            head = (self.words.base, self.words.hi, self.words.lo, self.words.radius, self.ray.direction)
            payload = b"".join(ROW.pack(*map(_coordinate, v), 0.0) for t in facets for v in (*head, *t.vertices))
        except Unresolved:
            # There is no permission to narrow geometry or reset direction.
            payload = None
        object.__setattr__(self, "payload", payload)


@dataclass(frozen=True)
class Packet:
    key: str
    complete: bool
    rows: tuple[tuple[float, float, float, float], ...]

    def __post_init__(self):
        object.__setattr__(self, "rows", tuple(tuple(row) for row in self.rows))


@dataclass(frozen=True)
class Result:
    action: str  # fast_entry/exact_entry, *_escape, unresolved, exact_pending
    reason: str
    ids: tuple[int, ...] = ()
    interval: tuple[Q, Q] | None = None
    point: tuple[Q, Q, Q] | None = None


def _rows(capture, rows):
    if len(capture.ids) != len(rows):
        raise Unresolved("complete software Vulkan receipt lost a facet")
    result = []
    for p, r in zip(capture.ids, rows, strict=True):
        if len(r) != 4 or any(not math.isfinite(x) for x in r):
            raise Unresolved("invalid numerical candidate readout")
        status, orientation, lo, hi = r
        if status == 0 and not any((orientation, lo, hi)):
            result.append(Bound(p, "miss"))
        elif status == 2 and not any((orientation, lo, hi)):
            # An ambiguous edge has no positive lower bound at this stage.
            result.append(Bound(p, "defer"))
        elif status == 1 and orientation in (0, 1) and 0 < lo <= hi:
            result.append(Bound(p, "hit", Q(lo), Q(hi), bool(orientation)))
        else:
            raise Unresolved("invalid bounded-triangle candidate status")
    return tuple(result)


def _clip(bounds, end):
    if end is None:
        return bounds
    clipped = []
    for b in bounds:
        if b.kind == "hit" and b.lo >= end:
            # Even its earliest possible travel is outside the open segment.
            b = Bound(b.primitive, "miss")
        elif b.kind == "hit" and b.hi >= end:
            # The native packet cannot decide the relation to the end yet.
            b = Bound(b.primitive, "defer", b.lo)
        clipped.append(b)
    return tuple(clipped)


def _exact(capture, budget, reason):
    if len(capture.ids) > budget:
        return Result("exact_pending", reason + ": exact budget exhausted")
    try:
        h = capture.scene.first(capture.ray, capture.previous)
    except Unresolved as exc:
        return Result("unresolved", str(exc))
    if h is None:
        return Result("exact_escape", reason)
    n = next(i for i, d in enumerate(capture.ray.direction) if d)
    t = (h.point[n] - capture.ray.origin[n]) / capture.ray.direction[n]
    if t <= 0:
        return Result("unresolved", "exact fallback failed to prove positive front travel")
    if capture.end is not None and t >= capture.end:
        return Result("exact_escape", "first exact positive boundary is outside the open segment")
    return Result("exact_entry", reason, h.primitives, (t, t), h.point)


def route(capture, packet, *, exact_budget, queue_capacity):
    """Commit only strictly separated fronts from verified outside origins.

    A retry may recover two coplanar faces at one exact depth, but never
    flips an outward normal, discards unowned zero hits, or moves the origin.
    """
    if any(type(n) is not int or n < 0 for n in (exact_budget, queue_capacity)):
        raise ValueError("invalid bounded runtime budgets")
    if packet is not None and (packet.key != capture.key or type(packet.complete) is not bool):
        return Result("unresolved", "stale or invalid bounded candidate receipt")
    if capture.payload is None:
        if packet is not None:
            return Result("unresolved", "no binary32 payload exists for the claimed receipt")
        return _exact(capture, exact_budget, "unpackable retained ray")
    if capture.previous is not None:
        return _exact(capture, exact_budget, "previous zero ownership requires exact retry")
    try:
        # Even a correct front normal does not license a previously invalid
        # path whose origin is already inside an opaque carrier.
        if any(c.locate(capture.ray.origin) != "outside" for c in capture.scene.carriers):
            return Result("unresolved", "non-exterior origin lacks an authorized previous event")
        if packet is None or not packet.complete:
            return _exact(capture, exact_budget, "incomplete native enumeration")
        rows = _clip(_rows(capture, packet.rows), capture.end)
        step = decide(rows, queue_capacity)
        if step.status == "miss":
            return Result("fast_escape", "no complete candidate certificate is inside the open segment")
        if step.status != "fast":
            return _exact(capture, exact_budget, "conservative candidate ordering: " + step.status)
        p, = step.candidates
        hit = next(b for b in rows if b.primitive == p)
        if not hit.entry:
            return _exact(capture, exact_budget, "bounded nearest candidate was a back face")
        return Result("fast_entry", "strictly separated positive front", (p,), (hit.lo, hit.hi))
    except Unresolved as exc:
        return Result("unresolved", str(exc))


def software_packets(captures, executable, icd="/usr/share/vulkan/icd.d/lvp_icd.json"):
    """Read live interval rows, enforcing software Vulkan before dispatch."""
    try:
        driver = json.loads(Path(icd).read_text())["ICD"]["library_path"]
    except (OSError,ValueError,TypeError,KeyError) as exc:
        raise Unresolved("software Vulkan ICD is unavailable") from exc
    if not isinstance(driver,str) or not Path(driver).name.startswith("libvulkan_lvp.so"):
        raise Unresolved("refusing non-llvmpipe Vulkan driver before launch")
    captures = tuple(captures)
    total = sum(len(c.ids) for c in captures)
    if not 0 < total <= MAX_ROWS or any(c.payload is None for c in captures):
        raise Unresolved("software Vulkan batch exceeds bound or lacks exact binary32 inputs")
    env = dict(os.environ, VK_DRIVER_FILES=str(icd), VK_ICD_FILENAMES=str(icd),
               PEN_TEST_REQUIRE_SOFTWARE="1", LP_NUM_THREADS="2")
    env.pop("VK_ADD_DRIVER_FILES", None)
    run = subprocess.run([str(Path(executable).resolve()), "main", "--anchor"], env=env,
                         input=b"".join(c.payload for c in captures), capture_output=True, check=True, timeout=30)
    info = next((x for x in run.stderr.decode().splitlines() if x.startswith("PENUMBRA_PROBE_ADAPTER ")), "")
    if "llvmpipe" not in info or "backend: Vulkan" not in info or "device_type: Cpu" not in info:
        raise Unresolved("software Vulkan adapter not positively identified")
    rows = tuple(READOUT.iter_unpack(run.stdout))
    if len(rows) != total:
        raise Unresolved("software Vulkan returned incomplete facet inventory")
    pos = 0
    out = []
    for c in captures:
        n = len(c.ids)
        out.append(Packet(c.key, True, rows[pos:pos+n]))
        pos += n
    return info, tuple(out)
