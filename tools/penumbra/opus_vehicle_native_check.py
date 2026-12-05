#!/usr/bin/env python3
"""Replay the Opus V perimeter envelope in native saved scene coordinates."""
import argparse
import hashlib
import json
from pathlib import Path
import math

import opus_v_vehicle as vehicle
from opus_mesh_provenance import inspect
from opus_release_gates import Refused, compare, need, read


def plane(camera, dimensions):
    need(camera["up"] == "z" and not camera.get("frame"), "unsupported camera frame")
    w, h = dimensions
    need(type(w) is int and type(h) is int and w > 0 and h > 0, "invalid viewport dimensions")
    yaw, pitch, roll, dist, fov = (camera[k] for k in ("yaw", "pitch", "roll", "distance", "fov"))
    need(all(math.isfinite(x) for x in (dist, fov, yaw, pitch, roll)) and dist > 0 and 0 < fov < math.pi,
         "invalid perspective camera")
    target = camera["target"]
    need(len(target) == 3 and all(math.isfinite(x) for x in target), "invalid camera target")
    cy, sy, cp, sp, cr, sr = map(float, (
        math.cos(yaw), math.sin(yaw), math.cos(pitch), math.sin(pitch),
        math.cos(roll), math.sin(roll)))
    back = (-sy*cp, -cy*cp, sp)
    right0 = (cy, -sy, 0)
    up0 = vehicle.cross(back, right0)
    right = vehicle.add(vehicle.scale(right0, cr), vehicle.scale(up0, sr))
    up = vehicle.add(vehicle.scale(up0, cr), vehicle.scale(right0, -sr))
    eye = vehicle.add(target, vehicle.scale(back, dist))
    hy = math.tan(fov/2)
    hx = hy * w/h

    def project(p):
        r = vehicle.sub(p, eye)
        depth = -vehicle.dot(back, r)
        need(depth > 0, "vehicle or road crossed camera eye plane")
        return (vehicle.dot(right, r)/(depth*hx), vehicle.dot(up, r)/(depth*hy))
    return project


def points(lo, hi):
    return [tuple(hi[k] if mask&(1<<k) else lo[k] for k in range(3)) for mask in range(8)]


def bounds(row):
    x = row["bounds"]
    lo, hi = x["min"], x["max"]
    need(len(lo) == len(hi) == 3 and all(math.isfinite(a) and math.isfinite(b) and a <= b
                                       for a,b in zip(lo,hi)), "invalid native AABB")
    return lo, hi


def car(frame, shift):
    p = vehicle.add(frame["position_mm"], shift)
    forward, up = frame["forward"], frame["up"]
    lateral = vehicle.cross(up, forward)
    return [vehicle.add(p, vehicle.add(vehicle.scale(forward, fx),
               vehicle.add(vehicle.scale(lateral, fy), vehicle.scale(up, fz))))
            for fx,fy,fz in points((-46.,-30.,-22.), (46.,30.,27.))]


def box(rows, pad=0.0):
    return ([min(q[i] for q in rows) - pad for i in range(3)],
            [max(q[i] for q in rows) + pad for i in range(3)])


def gap(a, b):
    return max(max(b[0][i]-a[1][i], a[0][i]-b[1][i]) for i in range(3))


def compose(original, captures, features, evidence):
    need(isinstance(captures, list) and len(captures) == 4, "incomplete native readback")
    scene, source_response, response, _ = captures
    need(response["name"] == "Opus V", "capture is not the native active Opus V setup")
    shot = response["setup"]
    checked = compare(original, source_response, scene, response, "v")
    need(checked["original_occurrences_preserved"] == 511 and checked["total_occurrences"] == 701,
         "not the authored perimeter inventory")
    groups = [(f.get("name"), i) for i,f in features.items()
              if f.get("name") in ("Opus V | vehicle", "Opus V | backdrop")]
    g = dict(groups)
    need(len(groups) == len(g) == 2, "missing or ambiguous authored render groups")
    excluded = set(g.values())
    obstacles, vehicle_bodies = [], []
    for row in scene["bodies"]:
        i = row["stable_target"]["feature"]
        if i not in excluded:
            obstacles.append(bounds(row))
        elif i == g["Opus V | vehicle"]:
            vehicle_bodies.append((row.get("name",""), bounds(row)))
    need(len(obstacles) == 588 and len(vehicle_bodies) == 111,
         "missing obstacles, car or route surfaces")
    floor_z = min(-47., bounds(original)[0][2] - 2.)
    shift = (-90., 0., floor_z - 31.)
    model = vehicle.build(layout="perimeter")
    vehicle.verify(model)
    frames = model["frames"]
    boxes = [car(f,shift) for f in frames]
    # The closed sequence carries its final equal-position endpoint; keep
    # the explicit wrap interval so frozen timeline and CAD audit agree.
    min_gap = min(gap(box(a+b,2.), obstacle)
                  for a,b in zip(boxes, boxes[1:]+boxes[:1]) for obstacle in obstacles)
    projection = plane(shot["camera"], (shot["width"], shot["height"]))
    # These are actual world AABBs from the saved model, excluding the one
    # archived pose of the car. Dynamic car bounds cover every sampled pose.
    static = [bounds for name,bounds in vehicle_bodies if not name.startswith("Opus V | Car ")]
    road = [bounds for name,bounds in vehicle_bodies if name.startswith("Opus V | Road blackened steel")]
    need(len(static) == 102 and len(road) == 26, "missing vehicle groups")
    min_clearance = evidence["composition"]["road_clearance"]["sampled_car_aabb_gap_mm"]
    need(math.isclose(min_gap, min_clearance, abs_tol=1e-8, rel_tol=0.) and min_gap > 3.,
         "native sampled car clearance got worse or mismatches the archived reveal")
    def margin(ps):
        return min(1.0 - max(abs(u),abs(v)) for u,v in map(projection,ps))
    dynamic = margin(p for frame in boxes for p in frame)
    road_margin = margin(p for a,b in road for p in points(a,b))
    station_margin = margin(p for a,b in static for p in points(a,b))
    need(min(dynamic, road_margin, station_margin) > 0, "vehicle or route leaves the saved camera")
    t, speed = [f["t_s"] for f in frames], [f["speed_mm_s"] for f in frames]
    return {"scope": "native_captured_world_AABB_and_sampled_vehicle_motion_not_render_qualification",
            "source_obstacles_and_stations": len(obstacles), "static_vehicle_group_bodies": len(static),
            "road_interval_bodies": len(road), "camera_dimensions": [shot["width"], shot["height"]],
            "poses_and_clearance_intervals": len(frames), "duration_s": t[-1]-t[0],
            "airborne_frames": sum(not f["contact"] for f in frames),
            "min_sampled_car_axis_gap_mm": min_gap, "min_speed_mm_s": min(speed), "max_speed_mm_s": max(speed),
            "car_margin_ndc": dynamic, "road_AABB_margin_ndc": road_margin,
            "static_vehicle_group_AABB_margin_ndc": station_margin,
            "render_qualified": False, "continuous_collision_qualified": False}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source_inventory", "candidate_archive", "candidate_native_readback"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--evidence", type=Path,
                        default=Path(__file__).with_name("evidence")/"opus-v-perimeter-circuit.json")
    p = parser.parse_args()
    try:
        original_pin = read(p.evidence.parent/"opus-full-original-audit.json")["inventory_sha256"]
        need(hashlib.sha256(p.source_inventory.read_bytes()).hexdigest() == original_pin,
             "source native inventory capture is not pinned")
        archive, features, _, meshes = inspect(p.candidate_archive)
        from opus_release_gates import pin
        capture = read(p.candidate_native_readback)
        need(pin(capture[2]["setup"]) == pin(archive["render"]["setups"]["Opus V"]),
             "saved pose and native readback disagree")
        for row in capture[0]["bodies"]:
            identity = row["stable_target"]
            need((identity["feature"], identity["definition"]) in meshes,
                 "geometry capture references an unknown mesh definition")
        result = compose(read(p.source_inventory), capture, features, read(p.evidence))
    except (Refused, KeyError, IndexError, TypeError, ValueError, OSError):
        parser.exit(2, "Opus V vehicle acceptance refused; check the captured scene and camera.\n")
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
