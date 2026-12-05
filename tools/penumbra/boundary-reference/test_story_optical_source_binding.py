"""Exact CPU regression for finite light connections after a proved camera path.

The expected shot and emitter sample must come from the trusted submission.
This test does not decode a production camera, authenticate a GPU fence, or
calculate Snell directions, caustic power, or the spot's angular profile.
"""

from dataclasses import dataclass, replace
from fractions import Fraction as Q
import hashlib
import json
import struct
import unittest

from boundary import Ray, Unresolved, qvec, sub
from certified_bvh import CertifiedBvh
from continuation import Continuation
from deferred_trace_queue import Address, DeferredQueue, SceneLease, Scope, resolve
from transport_history import Step, replay_packed


@dataclass(frozen=True)
class Shot:
    """Immutable camera/actor/light context known to the diagnostic host."""

    lease: SceneLease
    frame: int
    actor_pose: bytes
    light_rig: bytes

    def revision(self):
        if type(self.frame) is not int or not 0 <= self.frame < 2**32:
            raise Unresolved("invalid trusted story frame")
        if any(type(s) is not bytes or not 1 <= len(s) <= 65536
               for s in (self.actor_pose, self.light_rig)):
            raise Unresolved("invalid immutable story payload")
        s = self.lease.scope
        h = hashlib.sha256(b"penumbra finite-light diagnostic v1\0")
        h.update(struct.pack("<I4Q", self.frame, s.session, s.serial, s.generation, s.tile_epoch))
        h.update(struct.pack("<6I", *self.lease.window, self.lease.samples, self.lease.depth))
        payloads = (bytes.fromhex(self.lease.bvh.revision), self.lease.camera,
                    self.actor_pose, self.light_rig)
        for payload in payloads:
            h.update(struct.pack("<I", len(payload)))
            h.update(payload)
        return h.hexdigest()


def exact_emitter(point):
    try:
        if type(point) is not tuple or any(type(c) is bool for c in point):
            raise TypeError("expected exact XYZ")
        return qvec(point)
    except (TypeError, ValueError, ZeroDivisionError, OverflowError) as exc:
        raise Unresolved("invalid trusted finite emitter point") from exc


def connection_revision(shot, address, camera, emitter_id, emitter_point):
    """Fingerprint a selected emitter sample, not merely the scene's rig."""
    if type(emitter_id) is not int or not 0 <= emitter_id < 2**32:
        raise Unresolved("invalid trusted emitter identity")
    if not isinstance(address, Address) or not isinstance(camera, Ray):
        raise Unresolved("missing native sample address or exact camera-ray witness")
    h = hashlib.sha256(b"penumbra story connection v1\0")
    h.update(bytes.fromhex(shot.revision()))
    h.update(struct.pack("<5I", address.x, address.y, address.sample, address.bounce, emitter_id))
    words = [tuple(map(str, v)) for v in (camera.origin, camera.direction, exact_emitter(emitter_point))]
    h.update(json.dumps(words, separators=(",", ":"), ensure_ascii=True).encode("ascii"))
    return h.hexdigest()


def request_from_shot(shot, expected, queue, address, camera, steps, emitter_id, emitter_point):
    """Build an exclusive finite connection from a globally proved source.

    This lane only connects an exterior opaque receiver, potentially reached
    through glass. Transmission and finite-light geometry inside a medium
    need a separate native contract. The BVH, camera ray, prefix directions,
    and selected emitter point are supplied by the diagnostic host.
    """
    if connection_revision(shot, address, camera, emitter_id, emitter_point) != expected:
        raise Unresolved("stale shot or changed path address, camera ray, or emitter sample")
    steps = tuple(steps)
    if not steps or steps[-1].branch is not None or len(steps)-1 != address.bounce:
        raise Unresolved("connection does not stop at the stamped source bounce")
    history = replay_packed(camera, steps, shot.lease.bvh)
    if history.failure_step is not None:
        raise Unresolved(f"unproved camera source: {history.reason}")
    receiver = history.events[-1]
    if receiver.kind != "opaque-reflection" or receiver.medium_before:
        raise Unresolved("finite connection requires an exterior opaque receiver")
    incident = camera if len(steps) == 1 else history.events[-2].next_ray(steps[-2].outgoing)
    # No independently furnished producer horizon, approximate receiver
    # origin, or ray direction: the true chosen emitter is exactly at t=1.
    direction = sub(exact_emitter(emitter_point), receiver.point)
    if not any(direction):
        raise Unresolved("selected emitter coincides with the source")
    carried = Continuation.from_hit(incident, receiver, direction, "reflect",
                                    shot.lease.bvh.revision)
    return queue.submit(address, carried.ray, end=Q(1), source=carried,
                        expected_lease=shot.lease)


def facet(x, owner, *, glass=False, opposite=False, narrow=False):
    """A plane with independent glass, opaque receiver and blocker ownership."""
    xy = ((0, 0), (0, 1), (1, 0)) if not narrow else ((Q(1,2), 0), (Q(1,2), 1), (Q(3,2), 0))
    if opposite:
        xy = xy[0], xy[2], xy[1]
    words = [0.] * 36
    for i, (y, z) in zip((0, 4, 8), xy, strict=True):
        words[i:i+3] = x, y, z
    words[3] = owner
    words[35] = 1.5 if glass else 0
    return struct.pack("<36f", *words)


def capture(blocker=None):
    rows = (facet(0, 1, glass=True), facet(1, 1, glass=True, opposite=True),
            facet(2, 2))
    if blocker is not None:
        rows += (facet(blocker, 3, opposite=True, narrow=True),)
    leaf = struct.pack("<3fI3fI", 0, 0, 0, 0, 2, 1.5, 1, len(rows))
    return Shot(SceneLease(Scope(7, 52, 4, 9), CertifiedBvh(b"".join(rows), leaf),
                           b"trusted camera packed bytes", (0, 0, 32, 16), 16, 8),
                52, b"pose at frame 52", b"spot and other lighting at frame 52")


class StoryOpticalSourceBindingTest(unittest.TestCase):
    camera = Ray((-1, Q(1,8), Q(1,8)), (1, 0, 0))
    steps = (Step((0,), "transmit", (1, 0, 0)),
             Step((1,), "transmit", (1, 0, 0)), Step((2,)))
    emitter = (Q(5,4), Q(7,8), Q(1,8))
    address = Address(4, 5, 2, 2)
    emitter_id = 12

    def revision(self, shot, address=None, camera=None, emitter_id=None, emitter=None):
        return connection_revision(shot, address or self.address, camera or self.camera,
                                   self.emitter_id if emitter_id is None else emitter_id,
                                   self.emitter if emitter is None else emitter)

    def evaluate(self, blocker):
        shot = capture(blocker)
        queue = DeferredQueue(shot.lease, 2)
        request = request_from_shot(shot, self.revision(shot), queue, self.address,
                                    self.camera, self.steps, self.emitter_id, self.emitter)
        self.assertEqual(request.ray.at(request.end), self.emitter)
        self.assertEqual(request.ray.origin, (2, Q(1,8), Q(1,8)))
        self.assertEqual(request.source.medium, 0)
        return queue.publish(resolve(queue.claim()))

    def test_exact_finite_light_endpoint_orders_plus_tie_minus_ulp(self):
        x = self.emitter[0]
        ulp = Q(1, 2**23)
        hit = self.evaluate(x + ulp)
        self.assertEqual(hit.state, "hit")
        self.assertEqual(hit.receipt.event.hits[0].triangle.primitive, 3)
        self.assertEqual(hit.receipt.event.hits[0].t, 1 - ulp * Q(4,3))
        for cut in (None, x, x - ulp):
            self.assertEqual(self.evaluate(cut).state, "miss")

    def test_changed_frame_camera_actor_light_geometry_or_window_refuses(self):
        baseline = capture()
        queue = DeferredQueue(baseline.lease, 2)
        original = baseline.lease
        for wrong in (
                replace(baseline, frame=53),
                replace(baseline, actor_pose=b"same rounded pose"),
                replace(baseline, light_rig=b"different animated light at same frame"),
                replace(baseline, lease=replace(original, camera=b"changed camera")),
                replace(baseline, lease=replace(original, window=(0, 0, 16, 16))),
                replace(baseline, lease=replace(original, bvh=capture(Q(3,2)).lease.bvh))):
            with self.assertRaisesRegex(Unresolved, "stale shot"):
                request_from_shot(wrong, self.revision(baseline), queue, self.address,
                                  self.camera, self.steps, self.emitter_id, self.emitter)
            self.assertIsNone(queue.claim())

    def test_source_history_cannot_skip_a_nearer_transmissive_event(self):
        shot = capture()
        queue = DeferredQueue(shot.lease, 2)
        bad = (self.steps[0], replace(self.steps[1], expected_facets=(2,)), self.steps[2])
        with self.assertRaisesRegex(Unresolved, "not the first exact event"):
            request_from_shot(shot, self.revision(shot), queue, self.address,
                              self.camera, bad, self.emitter_id, self.emitter)
        self.assertIsNone(queue.claim())

    def test_scope_and_endpoint_fail_closed(self):
        shot = capture()
        queue = DeferredQueue(shot.lease, 2)
        for address, emitter in ((replace(self.address, bounce=1), self.emitter),
                                 (self.address, (3, Q(7,8), Q(1,8)))):
            with self.assertRaises(Unresolved):
                request_from_shot(shot, self.revision(shot, address=address, emitter=emitter),
                                  queue, address, self.camera, self.steps, self.emitter_id, emitter)
        self.assertIsNone(queue.claim())


    def test_selected_emitter_and_address_are_bound_even_with_same_saved_shot(self):
        shot = capture()
        queue = DeferredQueue(shot.lease, 2)
        for address, camera, emitter_id, emitter in (
                (replace(self.address, sample=3), self.camera, self.emitter_id, self.emitter),
                (self.address, replace(self.camera, origin=(-1, Q(1,8), Q(1,16))),
                 self.emitter_id, self.emitter),
                (self.address, self.camera, self.emitter_id + 1, self.emitter),
                (self.address, self.camera, self.emitter_id, (Q(5,4), Q(3,4), Q(1,8)))):
            with self.assertRaisesRegex(Unresolved, "stale shot"):
                request_from_shot(shot, self.revision(shot), queue, address,
                                  camera, self.steps, emitter_id, emitter)
        self.assertIsNone(queue.claim())


if __name__ == "__main__":
    unittest.main()
