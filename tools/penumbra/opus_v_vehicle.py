#!/usr/bin/env python3
"""Deterministic miniature vehicle and circuit fixture for Opus V.

Lengths are millimetres and Z is up. This is a cinematic benchmark, not a
four-wheel tyre/contact solver. The road arc length drives motion; the jump
uses gravity and exact take-off speed, with scripted throttle and grip on road.
"""
import argparse
from bisect import bisect_right
from dataclasses import dataclass
import json
from math import cos, isfinite, pi, sin, sqrt
from pathlib import Path


GRAVITY = 9810.0
WHEEL_RADIUS = 12.0
RIDE_HEIGHT = 18.0
TRACK_SPEED = 2450.0
BALLISTIC_LENGTH = 264.0
# For a level landing at range L and total launch speed v,
# v² = h² + (gL/(2h))². The larger root in h² is the shallow arc.
BALLISTIC_HORIZONTAL = sqrt(
    (TRACK_SPEED**2 + sqrt(TRACK_SPEED**4 - (GRAVITY * BALLISTIC_LENGTH)**2)) / 2
)
BALLISTIC_DURATION = BALLISTIC_LENGTH / BALLISTIC_HORIZONTAL
BALLISTIC_VERTICAL = GRAVITY * BALLISTIC_DURATION / 2
JUMP_SLOPE = BALLISTIC_VERTICAL / BALLISTIC_HORIZONTAL
BASE = 52.0
RAMP = 136.0
JUMP_Z = BASE + RAMP * JUMP_SLOPE / 2


def scale(v, s):
    return tuple(x * s for x in v)


def add(v, w):
    return tuple(a + b for a, b in zip(v, w))


def sub(v, w):
    return add(v, scale(w, -1.0))


def dot(v, w):
    return sum(a * b for a, b in zip(v, w))


def magnitude(v):
    return sqrt(dot(v, v))


def unit(v):
    return scale(v, 1.0 / magnitude(v))


def cross(v, w):
    x, y, z = v
    a, b, c = w
    return (y * c - z * b, z * a - x * c, x * b - y * a)


def straight(x0, x1, y):
    return lambda u: (x0 + (x1 - x0) * u, y, BASE)


def loop(x, y, radius, drift):
    def curve(u):
        a = 2 * pi * u
        # The gentle lateral corkscrew offset keeps the overpass separate.
        return (x + 50 * u + radius * sin(a),
                y + drift * u * u * (3 - 2 * u),
                BASE + radius * (1 - cos(a)))
    return curve


def turn(x, y, radius, start, radius_x=None):
    def curve(u):
        a = start + pi * u
        return (x + (radius if radius_x is None else radius_x) * cos(a), y + radius * sin(a), BASE)
    return curve


def ramp(x, falling, y=285.0):
    def curve(u):
        q = 1 - u if falling else u
        return x - RAMP * u, y, BASE + (JUMP_Z - BASE) * q * q
    return curve


def jump(u, y=285.0):
    t = u * BALLISTIC_DURATION
    return (132.0 - BALLISTIC_HORIZONTAL * t, y,
            JUMP_Z + GRAVITY * t * (BALLISTIC_DURATION - t) / 2)


@dataclass
class Segment:
    phase: str
    curve: object
    nodes: int
    speed: float = TRACK_SPEED
    bank: float = 0.0
    airborne: bool = False

    def __post_init__(self):
        # Dense LUT for approximately constant arc-length traversal on road.
        self.arc = [0.0]
        self.resolution = 1024
        last = self.curve(0.0)
        for i in range(1, self.resolution + 1):
            p = self.curve(i / self.resolution)
            self.arc.append(self.arc[-1] + magnitude(sub(p, last)))
            last = p
        self.duration = BALLISTIC_DURATION if self.airborne else self.arc[-1] / self.speed

    def param(self, time):
        ratio = max(0.0, min(1.0, time / self.duration))
        if self.airborne or ratio in (0.0, 1.0):
            return ratio
        target = ratio * self.arc[-1]
        i = bisect_right(self.arc, target) - 1
        return (i + (target - self.arc[i]) / (self.arc[i + 1] - self.arc[i])) / self.resolution

    def pose(self, u):
        epsilon = 1e-5
        a, b = max(0.0, u - epsilon), min(1.0, u + epsilon)
        forward = unit(sub(self.curve(b), self.curve(a)))
        if self.phase.startswith("loop"):
            lateral = unit(sub((0.0, 1.0, 0.0), scale(forward, forward[1])))
        else:
            lateral = unit(cross((0.0, 0.0, 1.0), forward))
        up = cross(forward, lateral)
        angle = self.bank * sin(pi * u) ** 2
        lateral = add(scale(lateral, cos(angle)), scale(up, sin(angle)))
        return self.curve(u), forward, lateral, cross(forward, lateral)


def optical_chicane(u, lane_y=-221.0, amplitude=48.0):
    # A C1 join at either end of the former straight keeps both loops and
    # jump unchanged and gives the track a full lateral S-bend.
    return (-320.0 + 500.0 * u, lane_y + amplitude * sin(2 * pi * u) * sin(pi * u)**2, BASE)


def optic_markers(segment):
    markers = []
    for kind, (u, side) in zip(("prism", "lens", "filter"),
                               ((0.28, 1), (0.50, -1), (0.72, 1))):
        pos, _, lateral, up = segment.pose(u)
        markers.append(dict(kind=kind, center_mm=add(add(pos, scale(lateral, side * 76.0)),
                                                     scale(up, 22.0)), u=u))
    return markers


def oriented_distance(p, center, basis, half):
    d = sub(p, center)
    return sqrt(sum(max(0.0, abs(dot(d, axis)) - h)**2
                    for axis, h in zip(basis, half)))


def chicane_clearance(segments, markers):
    # Conservative geometry envelopes for every original and new segment,
    # including inverted poses. Radius 26 mm contains all rendered optics.
    # This is a deterministic dense regression, not continuous collision simulation.
    result = []
    for marker in markers:
        center = marker["center_mm"]
        road = car = float("inf")
        for segment in segments:
            for i in range(1201):
                p, f, y, z = segment.pose(i / 1200)
                axes = (f, y, z)
                car = min(car, oriented_distance(center, add(add(p, scale(z, 20.0)), scale(f, 0.5)),
                                                axes, (42.5, 29.0, 23.0)) - 26.0)
                # The road segments are at most 21 mm long in this region;
                # extending each sampled cross-section by 11 mm covers the ribbon.
                if not segment.airborne:
                    road = min(road, oriented_distance(center, add(p, scale(z, 1.5)),
                                                       axes, (11.0, 32.0, 4.5)) - 26.0)
        assert car >= 12.0 and road >= 12.0, (marker, car, road)
        result.append(dict(kind=marker["kind"], road_mm=road, car_mm=car))
    return result


def circuit(layout="perimeter"):
    if layout == "perimeter":
        # Runs outside the CAD assembly's silhouette and inside the
        # individual benchmark islands. Only the two loops and jump rise
        # away from the floor. All coordinates remain on the same lap.
        fore, bridge, rear, amplitude = -510.0, -445.0, 423.0, 28.0
        copper_drift = 65.0
        east_radius, west_radius, turn_nodes, east_x = 174.0, 154.0, 66, 634.0
    elif layout == "overhead":
        fore, bridge, rear, amplitude = -285.0, -221.0, 285.0, 48.0
        copper_drift = 64.0
        east_radius, west_radius, turn_nodes, east_x = 285.0, 285.0, 48, 575.0
    else:
        raise ValueError(f"unknown route layout: {layout}")
    mid_y, ry = (fore + rear) * 0.5, (rear - fore) * 0.5
    return [
        Segment("launch_straight", straight(-575, -370, fore), 14),
        Segment("loop_copper", loop(-370, fore, 116, copper_drift), 74),
        Segment("optical_chicane", lambda u: optical_chicane(u, bridge, amplitude), 56, speed=2100.0),
        Segment("loop_violet", loop(180, bridge, 152, -copper_drift), 86),
        Segment("ridge_straight", straight(230, east_x, fore), 18),
        Segment("sunset_banked_turn", turn(east_x, mid_y, ry, -pi / 2, east_radius), turn_nodes,
                speed=1800.0 if layout == "perimeter" else TRACK_SPEED, bank=-0.59),
        Segment("jump_approach", straight(east_x, 268, rear), 16),
        Segment("takeoff_ramp", ramp(268, False, rear), 14),
        Segment("ballistic_jump", lambda u: jump(u, rear), 16, airborne=True),
        Segment("landing_ramp", ramp(-132, True, rear), 14),
        Segment("recovery_straight", straight(-268, -575, rear), 16),
        Segment("midnight_banked_turn", turn(-575, mid_y, ry, pi / 2, west_radius), turn_nodes,
                speed=1800.0 if layout == "perimeter" else TRACK_SPEED, bank=-0.59),
    ]

def sample(segments, times, time):
    i = min(len(segments) - 1, bisect_right(times, time) - 1)
    segment = segments[i]
    u = segment.param(time - times[i])
    return segment, u, segment.pose(u)


def build(fps=120, layout="perimeter"):
    segments = circuit(layout)
    times = [0.0]
    for segment in segments:
        times.append(times[-1] + segment.duration)
    track = []
    for segment in segments:
        # Keep road endpoints on both sides of the physical jump gap.
        count = segment.nodes
        for i in range(count):
            u = i / count
            p, _, lateral, up = segment.pose(u)
            track.append(dict(position_mm=p, lateral=lateral, up=up,
                              on_track=not segment.airborne or i == 0,
                              phase=segment.phase))
    # Sample jump events exactly, in addition to the evenly spaced timeline.
    ticks = sorted({i / fps for i in range(int(times[-1] * fps) + 1)}
                   | {times[-1]} | {times[i] for i in (8, 9)})
    frames = []
    spring, spring_velocity = [0.0] * 4, [0.0] * 4
    wheel = 0.0
    prev_time = 0.0
    for t in ticks:
        segment, u, (p, forward, lateral, up) = sample(segments, times, t)
        dt = t - prev_time
        midpoint = sample(segments, times, (t + prev_time) / 2)[0]
        if not midpoint.airborne:
            wheel += midpoint.speed * dt / WHEEL_RADIUS
        if segment.airborne:
            speed = sqrt(BALLISTIC_HORIZONTAL**2 + (BALLISTIC_VERTICAL - GRAVITY * BALLISTIC_DURATION * u)**2)
            targets = [-2.4] * 4
            # A linear offset joins both sprung chassis endpoints without
            # adding a rotating road-normal offset or extra acceleration.
            launch_offset = scale(segments[7].pose(1.0)[3], RIDE_HEIGHT)
            land_offset = scale(segments[9].pose(0.0)[3], RIDE_HEIGHT)
            chassis = add(p, add(scale(launch_offset, 1.0 - u), scale(land_offset, u)))
        else:
            speed = segment.speed
            # d(tangent)/ds gives centripetal acceleration. Effective spring
            # compression combines normal loading, axle pitch and body roll.
            lo, hi = max(0.0, u - 0.005), min(1.0, u + 0.005)
            pl, fl, _, _ = segment.pose(lo)
            ph, fh, _, _ = segment.pose(hi)
            acceleration = scale(sub(fh, fl), speed**2 / magnitude(sub(ph, pl)))
            load = add(acceleration, (0.0, 0.0, GRAVITY))
            normal_g, side_g = dot(load, up) / GRAVITY, dot(load, lateral) / GRAVITY
            pitch = 0.6 * forward[2]
            targets = [0.8 * (normal_g - 1) + s * 0.35 * side_g + a * pitch
                       for a, s in ((1, 1), (1, -1), (-1, 1), (-1, -1))]
            # Spring visualized at the wheels; chassis offset remains fixed
            # so the scripted landing joins its exact world-space endpoint.
            chassis = add(p, scale(up, RIDE_HEIGHT))
        steps = max(1, int(dt / 0.003) + 1)
        for _ in range(steps):
            for i, target in enumerate(targets):
                goal = max(-3.0, min(5.5, target))
                step = dt / steps
                spring_velocity[i] += (760 * (goal - spring[i]) - 42 * spring_velocity[i]) * step
                spring[i] += spring_velocity[i] * step
        frames.append(dict(t_s=t, position_mm=chassis, forward=forward, up=up,
                           wheel_angle_rad=wheel, suspension_mm=tuple(spring),
                           contact=not segment.airborne, phase=segment.phase,
                           speed_mm_s=speed))
        prev_time = t
    markers = optic_markers(segments[2])
    return dict(track=track, frames=frames, schema="opus-v-vehicle-v3" if layout == "perimeter" else "opus-v-vehicle-v2",
                layout=layout,
                optic_markers=markers, optic_clearance=chicane_clearance(segments, markers),
                wheel_radius_mm=WHEEL_RADIUS, ride_height_mm=RIDE_HEIGHT,
                track_width_mm=62, closed=True, duration_s=times[-1],
                segment_timing=[dict(phase=s.phase, start_s=times[i], end_s=times[i+1])
                                for i, s in enumerate(segments)])


def verify(model):
    segments = circuit(model["layout"])
    assert len(model["track"]) <= 500
    for i, segment in enumerate(segments):
        nxt = segments[(i + 1) % len(segments)]
        p, f, _, _ = segment.pose(1.0)
        q, g, _, _ = nxt.pose(0.0)
        assert magnitude(sub(p, q)) < 1e-9, (segment.phase, nxt.phase, p, q)
        assert dot(f, g) > 0.99999, (segment.phase, nxt.phase, f, g)
    takeoff, flight, landing = segments[7:10]
    # Verify magnitudes and directions independently at both real joins;
    # the general path check above already verifies position and tangent.
    for ground, u in ((takeoff, 1.0), (landing, 0.0)):
        _, tangent, _, _ = ground.pose(u)
        step = 1e-6
        lo, hi = (0., step) if u == 1.0 else (1. - step, 1.)
        average = scale(sub(flight.curve(hi), flight.curve(lo)), 1.0 / ((hi - lo) * flight.duration))
        assert magnitude(sub(scale(tangent, ground.speed), average)) < 0.05, (ground.phase, tangent, average)
    track = model["track"]
    for i, point in enumerate(track):
        prev = track[i - 1]
        assert magnitude(sub(point["position_mm"], prev["position_mm"])) > 1e-5
        assert abs(dot(point["up"], point["lateral"])) < 1e-10
        assert abs(magnitude(point["up"]) - 1.0) < 1e-10
    for phase in ("loop_copper", "loop_violet"):
        assert min(p["up"][2] for p in track if p["phase"] == phase) < -0.99
    frames = model["frames"]
    assert magnitude(sub(frames[0]["position_mm"], frames[-1]["position_mm"])) < 0.001
    airborne = [f for f in frames if not f["contact"]]
    assert len(airborne) >= 3
    assert len({f["wheel_angle_rad"] for f in airborne}) == 1
    v = airborne[1:-1]
    for a, b, c in zip(v, v[1:], v[2:]):
        dt = b["t_s"] - a["t_s"]
        if abs(dt - (c["t_s"] - b["t_s"])) < 1e-8:
            measured = (c["position_mm"][2] - 2 * b["position_mm"][2] + a["position_mm"][2]) / dt**2
            assert abs(measured + GRAVITY) < 1e-4, measured
    for a, b in zip(frames, frames[1:]):
        assert a["t_s"] < b["t_s"]
        assert a["wheel_angle_rad"] <= b["wheel_angle_rad"]
        assert abs(dot(b["forward"], b["up"])) < 1e-10
        assert all(isfinite(x) and -3.2 <= x <= 6.0 for x in b["suspension_mm"])
    for axis, limit in enumerate((1800, 1200, 650)):
        values = [p["position_mm"][axis] for p in track]
        assert max(values) - min(values) < limit


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--layout", choices=("perimeter", "overhead"), default="perimeter")
    args = parser.parse_args()
    model = build(layout=args.layout)
    verify(model)
    args.output.write_text(json.dumps(model, allow_nan=False, separators=(",", ":")) + "\n",
                           encoding="utf-8")


if __name__ == "__main__":
    main()
