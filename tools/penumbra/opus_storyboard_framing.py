#!/usr/bin/env python3
"""Measure conservative editorial framing at every scheduled capture frame."""
import argparse
from collections import defaultdict
import hashlib
import json
from pathlib import Path

from opus_release_gates import Refused, need, read
from opus_mesh_provenance import inspect
from opus_storyboard_gate import (
    FPS, DIMENSIONS, SHOTS, analyze_timeline, classify_groups, completeness, plan_samples,
)
from opus_vehicle_native_check import bounds, car, plane, points
import opus_v_vehicle as vehicle


def framing(rows, camera, groups, floor):
    """Report cut-safe AABB framing; negative margin does not prove pixel clipping."""
    analyze_timeline(rows)
    roles = {name: anchors for name, _, anchors, *_ in SHOTS}
    route = vehicle.circuit("perimeter")
    times = [0.]
    for segment in route:
        times.append(times[-1]+segment.duration)
    shift = (-90., 0., min(-47.,floor-2.)-31.)
    stats = {}
    for idx, name, pose, _, _, car_pos, _ in rows:
        s = stats.setdefault(name, dict(frames=0, fitted_frames=0, behind_eye_frames=0,
                                        min_ndc_margin=None, start_fits=None, end_fits=None))
        dyn = []
        if car_pos is not None:
            pos, forward, _, up = vehicle.sample_chassis(route,times,idx/FPS % times[-1])
            need(pos == car_pos, "storyboard vehicle pose does not match route")
            dyn = car(dict(position_mm=pos, forward=forward, up=up),shift)
        checked = dyn
        if name != "car-follow":
            checked += [corner for role in roles[name] for corner in groups[role]]
        need(checked, "shot has no fitting targets")
        yaw, pitch, distance, *target = pose
        project = plane(camera | dict(yaw=yaw,pitch=pitch,distance=distance,target=target), DIMENSIONS)
        try:
            margin = min(1.-max(abs(u),abs(v)) for u,v in map(project,checked))
        except Refused:
            s["behind_eye_frames"] += 1
            fits = False
        else:
            fits = margin >= 0.
            s["min_ndc_margin"] = margin if s["min_ndc_margin"] is None else min(s["min_ndc_margin"],margin)
        if not s["frames"]:
            s["start_fits"] = fits
        s["end_fits"] = fits
        s["frames"] += 1
        s["fitted_frames"] += fits
    return dict(dimensions=DIMENSIONS, sampled_frames=len(rows), shots=stats,
                all_frames_fit=all(s["frames"]==s["fitted_frames"] for s in stats.values()),
                scope="static_saved_AABB_and_dynamic_vehicle_envelope_no_pixel_or_occlusion_checks")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("original_inventory","candidate_archive","candidate_native_readback"):
        parser.add_argument(key, type=Path)
    p = parser.parse_args()
    settings = Path(__file__).with_name("evidence")/"opus-full-original-audit.json"
    try:
        need(hashlib.sha256(p.original_inventory.read_bytes()).hexdigest() ==
             read(settings)["inventory_sha256"], "untrusted source inventory")
        doc, features, _, meshes = inspect(p.candidate_archive)
        original, captures = read(p.original_inventory),read(p.candidate_native_readback)
        _, shot, role_bounds = completeness(original,captures,doc,features,meshes)
        scene = captures[0]
        ids = {i: role for role,i in classify_groups(features).items()}
        groups = defaultdict(list)
        for body in scene["bodies"]:
            role = ids.get(body["stable_target"]["feature"])
            if role and not (role=="vehicle" and body["name"].startswith("Opus V | Car ")):
                groups[role] += points(*bounds(body))
        floor = original["bounds"]["min"][2]
        camera = shot["camera"]
        rows = plan_samples(camera,shot["job"]["options"]["lighting"]["area_lights"],role_bounds,floor)
        report = framing(rows,camera,groups,floor)
        print(json.dumps(report,indent=2,allow_nan=False))
        return 0 if report["all_frames_fit"] else 1
    except (Refused, KeyError, TypeError, IndexError, ValueError, OSError):
        parser.exit(2, "Opus framing audit refused; check the pinned saved scene and native capture.\n")


if __name__ == "__main__":
    raise SystemExit(main())
