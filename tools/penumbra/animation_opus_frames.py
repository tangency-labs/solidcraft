#!/usr/bin/env python3
"""Lower verified Opus storyboard frames without editing a project or submitting jobs."""
import argparse
import copy
import hashlib
import json
import re
from pathlib import Path

from opus_mesh_provenance import inspect
from opus_release_gates import Refused, need, pin, read_native_readback, read_original_inventory
from opus_storyboard_gate import FPS, DIMENSIONS, analyze_timeline, completeness, plan_samples
import opus_v_vehicle as vehicle


def digest(value):
    return hashlib.sha256(pin(value).encode()).hexdigest()


def chassis_sampler(floor):
    route = vehicle.circuit("perimeter")
    times = [0.]
    for segment in route:
        times.append(times[-1] + segment.duration)
    shift = (-90., 0., min(-47., floor - 2.) - 31.)

    def at(index):
        center, f, l, u = vehicle.sample_chassis(route, times, (index / FPS) % times[-1])
        return center, dict(position_mm=vehicle.add(center, shift), forward=f, lateral=l, up=u)
    return at


def moving_targets(scene):
    def group(matches, exact):
        records = [copy.deepcopy(b["stable_target"]) for b in scene["bodies"] if matches(b["name"])]
        need(len(records) == exact and len({pin(v) for v in records}) == exact, "stale moving targets")
        return records
    rotor_prefixes = tuple(f"Opus V - mechanical {i:03d}: " for i in range(2, 9))
    return group(lambda n: n.startswith("Opus V | Car "), 9), group(lambda n: n.startswith(rotor_prefixes), 7)


def bind_frame(row, saved, clip, chassis, car_targets, rotor_targets):
    index, shot, camera_values, light_index, area_key, sampled_car, rotor = row
    need(type(index) is int and 0 <= index < 60 * FPS and isinstance(shot, str), "invalid editorial frame")
    need(isinstance(clip, str) and re.fullmatch(r"[a-f0-9]{64}", clip), "invalid clip identity")
    need(saved["job"]["method"] == "gpu_path" and saved["job"]["options"]["linear_exr"] is True,
         "saved shot does not retain the linear master")
    settings = copy.deepcopy(saved)
    settings["width"], settings["height"] = DIMENSIONS
    yaw, pitch, distance, *look = camera_values
    settings["camera"].update(yaw=yaw, pitch=pitch, distance=distance, target=look)
    lights = settings["job"]["options"]["lighting"]["area_lights"]
    need(type(light_index) is int and 0 <= light_index < len(lights), "stale key light slot")
    *center, gain = area_key
    authored = lights[light_index]
    authored.update(center=center, radiance=[x * gain for x in authored["radiance"]])
    motion = []
    if sampled_car is not None:
        center, pose = chassis(index)
        need(center == sampled_car and car_targets, "stale chassis pose or targets")
        motion.append(dict(channel="vehicle", targets=copy.deepcopy(car_targets), pose=pose))
    if rotor is not None:
        need(rotor_targets, "stale rotor targets")
        # A phase channel is not a world-space transform until the editor/
        # native evaluator resolves its pivot and local axes from the scene.
        motion.append(dict(channel="rotor", targets=copy.deepcopy(rotor_targets), phase_rad=rotor))
    # This is the ordinary inline saved-job RPC form. No fake motion key is
    # appended to the request. The host must stage any object pose separately.
    staged = dict(clip=clip, index=index, time=[index, FPS], shot=shot,
                  settings=settings, occurrence_motion=motion)
    return dict(sample=digest(staged), **staged)


def ordinary_image_request(frame):
    need(not frame["occurrence_motion"], "animated occurrence poses require native staging")
    state = {k: v for k, v in frame.items() if k != "sample"}
    need(frame["sample"] == digest(state), "frame payload changed after binding")
    return dict(experimental_executor="penumbra", replace=False, settings=copy.deepcopy(frame["settings"]))


def run(original_path, archive, capture_path):
    original = read_original_inventory(original_path)
    # Bind the actual reopened readback and original. Reuse the release
    # gate's saved-vs-native comparisons; the report emits no asset records.
    captures = read_native_readback(capture_path)
    doc, features, _, meshes = inspect(archive)
    _, saved, framing = completeness(original, captures, doc, features, meshes)
    floor = original["bounds"]["min"][2]
    base = digest(saved)
    rows = plan_samples(saved["camera"], saved["job"]["options"]["lighting"]["area_lights"], framing, floor)
    analyze_timeline(rows)
    clip = digest(dict(scene=digest(captures[0]), settings=base, timeline=digest(rows), frame_rate=FPS))
    car, rotor = moving_targets(captures[0])
    chassis = chassis_sampler(floor)
    samples, moving, still = set(), 0, 0
    for row in rows:
        bound = bind_frame(row, saved, clip, chassis, car, rotor)
        need(len(bound["settings"]["job"]["options"]["lighting"]["punctual_lights"]) == 7,
             "authored punctual light disappeared")
        if bound["occurrence_motion"]:
            try:
                ordinary_image_request(bound)
            except Refused:
                moving += 1
            else:
                raise Refused("unstaged animated occurrence reached single-image submission")
        else:
            ordinary_image_request(bound)
            still += 1
        samples.add(bound["sample"])
    need(digest(saved) == base and len(samples) == len(rows), "frame selection mutated or collided")
    return dict(frames=len(samples), scene_unchanged=True, native_capture_or_render_launched=False,
                camera_light_only_requests=still, occurrence_staging_required=moving,
                vehicle_target_records=len(car), rotor_candidate_target_records=len(rotor),
                source="audited saved Opus V, read-only capture and scripted storyboard")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("original_inventory", "candidate_archive", "candidate_native_readback"):
        parser.add_argument(key, type=Path)
    p = parser.parse_args()
    try:
        report = run(p.original_inventory, p.candidate_archive, p.candidate_native_readback)
        print(json.dumps(report, indent=2, allow_nan=False))
    except (Refused, KeyError, TypeError, IndexError, ValueError, OSError):
        parser.exit(2, "Animation frame binding refused; check the pinned saved scene and capture.\n")


if __name__ == "__main__":
    main()
