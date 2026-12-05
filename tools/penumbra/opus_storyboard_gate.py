#!/usr/bin/env python3
"""Read-only authored scene audit and a dry-run 60-second storyboard.

The planned samples are not renderer submissions, scene edits, or proof of
occlusion, denoising, spectral quality or device capacity.
"""
import argparse
from collections import Counter
import hashlib
import json
import math
from pathlib import Path

from opus_release_gates import Refused, compare, need, pin, read
from opus_mesh_provenance import inspect
import opus_v_vehicle as vehicle

FPS = 24
DIMENSIONS = (3840, 2160)
# Duration in seconds, role anchors, ordered authored light index to animate,
# orbit travel in radians, and rotor turns. Camera/lighting/object tracks have
# deliberately distinct easing, frequency and values.
SHOTS = (
    ("establish", 8, ("vehicle", "mechanical"), 0, .13, 1),
    ("material-sweep", 10, ("materials",), 1, -.16, 0),
    ("optical-traverse", 11, ("optical",), 2, .14, 0),
    ("rotor-detail", 9, ("mechanical",), 3, -.12, 4),
    ("car-follow", 14, ("vehicle",), 1, .10, 0),
    ("reveal", 8, ("vehicle", "mechanical"), 0, -.19, 2),
)
MESH_ROLES = {"optical":37, "materials":15, "mechanical":25, "vehicle":111, "backdrop":2}


def number(x):
    return type(x) in (float,int) and math.isfinite(x)


def vec3(v):
    return isinstance(v,list) and len(v) == 3 and all(number(x) for x in v)


def within(x, a, b):
    return number(x) and a <= x <= b


def classify_groups(features):
    ids = {}
    for key, feature in features.items():
        name = feature.get("name","")
        if name.startswith("Opus V | ") and name.removeprefix("Opus V | ") in MESH_ROLES:
            role = name.removeprefix("Opus V | ")
            need(role not in ids, "ambiguous storyboard feature identity")
            ids[role] = key
    need(set(ids) == set(MESH_ROLES), "missing storyline feature group")
    return ids


def completeness(original, captures, document, features, meshes):
    scene, source, current, compatibility = captures
    need(current["name"] == "Opus V" and compatibility["name"] == "Opus V - finite-light compatibility",
         "active setup and compatibility setup must be distinct")
    result = compare(original, source, scene, current, "v")
    need(result["total_occurrences"] == 701 and result["original_occurrences_preserved"] == 511,
         "unexpected saved scene inventory")
    shot = current["setup"]
    need(pin(shot) == pin(document["render"]["setups"]["Opus V"]), "stale saved setup readback")
    need(pin(compatibility["setup"]) == pin(document["render"]["setups"][compatibility["name"]]),
         "stale compatibility setup readback")
    app = document["appearances"]["bodies"]
    ids = classify_groups(features)
    by_feature = {i: role for role,i in ids.items()}
    material_counts, role_counts, pbr_counts = Counter(), Counter(), Counter()
    role_bounds = {}
    targets = set()
    for b in scene["bodies"]:
        target = b["stable_target"]
        k = target["feature"]
        need((k,target["definition"]) in meshes, "stale native mesh identity")
        targets.add(pin(target))
        a = app[b["name"]]
        need(vec3(a["color"]) and all(0 <= v <= 255 for v in a["color"]) and
             within(a["opacity"],0,1) and a["color"] == b["color"] and a["opacity"] == b["opacity"],
             "native appearance does not match the saved body")
        role = by_feature.get(k, "source")
        role_counts[role] += 1
        if role in MESH_ROLES:
            lo,hi = (b["bounds"][f] for f in ("min","max"))
            need(vec3(lo) and vec3(hi) and all(x<=y for x,y in zip(lo,hi)), "invalid role framing bounds")
            extent = role_bounds.setdefault(role,(list(lo),list(hi)))
            for i,(l,h) in enumerate(zip(lo,hi)):
                extent[0][i] = min(extent[0][i],l)
                extent[1][i] = max(extent[1][i],h)
        if "pbr" in a:
            p = a["pbr"]
            need(all(within(p[q],0,1) for q in ("metallic","roughness"))
                 and within(p["dielectric_ior"],1,4), "invalid authored PBR parameters")
            pbr_counts[role] += 1
            material_counts["explicit_pbr"] += 1
        else:
            material_counts["color_opacity_only"] += 1
    need(all(role_counts[k] == pbr_counts[k] == n for k,n in MESH_ROLES.items()),
         "added material or geometry group is incomplete")
    need(len(targets) == 701 and sum(material_counts.values()) == 701, "incomplete scene appearance")
    opt = shot["job"]["options"]
    light = opt["lighting"]
    area = light["area_lights"]
    need(len(area) == 4 and len(light["punctual_lights"]) == 7, "lost original lights")
    for x in area:
        need(all(vec3(x[k]) for k in ("center","u","v","radiance"))
             and vehicle.magnitude(vehicle.cross(x["u"],x["v"])) > 0
             and all(v >= 0 for v in x["radiance"]) and any(x["radiance"]), "invalid area light")
    for x in light["punctual_lights"]:
        need(all(vec3(x[k]) for k in ("position_mm","color")) and
             all(within(x[k],0,1e9) for k in ("intensity","reference_distance_mm","minimum_distance_mm"))
             and x["intensity"] > 0 and x["reference_distance_mm"] > 0, "invalid punctual light")
    ageing = opt["aging"]
    need(len(ageing) == 7 and all(x.get("enabled",True) is True for x in ageing),
         "original aging order not available")
    for x in ageing:
        need(pin(x["target"]) in targets and number(x["scale_mm"]) and x["scale_mm"] > 0,
             "stale aging target")
    count_shadows = lambda s: sum(o["optics"].get("shadow_transmission") is True
                                  for o in s["setup"]["optics"])
    source_shadows, current_shadows, compatibility_shadows = map(count_shadows,(source,current,compatibility))
    need(source_shadows == current_shadows == 30 and compatibility_shadows == 0,
         "saved transport intent differs from the known active and trial captures")
    return ({
        "body_appearances_match_native": 701, **material_counts,
        "added_groups_with_explicit_pbr": dict(MESH_ROLES),
        "area_lights": 4, "point_lights": 5, "spot_lights": 2,
        "original_transmissive_shadow_requests": current_shadows,
        "compatibility_transmissive_shadow_requests": compatibility_shadows,
        "active_aging_layers_in_original_order": len(ageing),
        "optical_bindings": len(shot["optics"]), "coat_bindings": len(shot["coats"]),
        "surface_bindings": len(shot["surfaces"]),
        "scope": "authored_appearance_and_setting_completeness_only",
    }, shot, role_bounds)


def smooth(p):
    return p*p*(3.-2.*p)


def plan_samples(camera, lights, role_bounds, source_floor, shots=SHOTS):
    need(vec3(camera["target"]) and number(source_floor) and 0 < camera["fov"] < math.pi and
         all(number(camera[k]) for k in ("yaw","pitch","distance","fov")) and camera["distance"] > 0,
         "invalid saved camera or world floor")
    route = vehicle.circuit("perimeter")
    route_times = [0.]
    for s in route:
        route_times.append(route_times[-1] + s.duration)
    lap = route_times[-1]
    result = []
    cursor = 0
    for name, duration_s, anchors, light_id, orbit, turns in shots:
        need(type(duration_s) is int and duration_s > 0 and light_id in range(len(lights)),
             "invalid editorial shot length or light identity")
        need(name and anchors and all(a in MESH_ROLES for a in anchors), "unqualified editorial anchors")
        n = duration_s * FPS
        key = lights[light_id]
        center = key["center"]
        if len(anchors) == 1 and name != "car-follow":
            lo,hi = role_bounds[anchors[0]]
            look = tuple((a+b)*.5 for a,b in zip(lo,hi))
            # Bounding sphere at center provides a starting framing distance
            # (not a pixel or occlusion qualification). Reserve 14% headroom.
            r = vehicle.magnitude(vehicle.sub(hi,lo))*.5
            distance = max(20.,1.14*r/math.sin(camera["fov"]*.5))
        else:
            look = tuple(camera["target"])
            # Wide cuts rotate around the full scene. The still saved camera
            # has less headroom than the animated orbit needs for static bounds.
            # Keep the shot framing audit as the gate on this editorial dolly.
            distance = 1.12*camera["distance"]
        for i in range(n):
            x = i / (n - 1)
            ease = smooth(x)
            # Camera uses monotonic eased orbit/zoom. Light makes its own
            # quarter orbit with a gain pulse, never deleting an emitter.
            yaw = camera["yaw"] + orbit*(ease-.5)
            pitch = camera["pitch"] + .025*math.sin(math.pi*x)
            camera_scale = .97 + .03*ease
            light_wave = math.sin(2*math.pi*(.06 + .83*x))
            key_center = [center[0]+34*light_wave,center[1],
                          center[2]+18*math.sin(math.pi*x)]
            key_gain = 1.0+.12*light_wave
            route_phase_s = ((cursor+i)/FPS) % lap
            car_center = vehicle.sample_chassis(route,route_times,route_phase_s)[0] if "vehicle" in anchors else None
            aiming = look
            amount = distance
            if name == "car-follow":
                need(car_center is not None, "follow shot has no scripted moving vehicle")
                aiming = vehicle.add(car_center,(-90.,0.,min(-47.,source_floor-2.)-31.))
                amount = 240.
            rotor = (2*math.pi*turns*x) if turns else None
            result.append((cursor+i, name, (yaw,pitch,amount*camera_scale,*aiming), light_id,
                           (*key_center,key_gain), car_center, rotor))
        cursor += n
    return result


def bounded_tuple(values, size):
    return isinstance(values, tuple) and len(values) == size and all(number(v) for v in values)


def analyze_timeline(rows):
    need(len(rows) == 60*FPS, "timeline is not one finite minute at the intended frame rate")
    frame_counts, transitions = Counter(), Counter()
    cursor = 0
    for name, duration_s, anchors, light_id, _, turns in SHOTS:
        end = cursor + duration_s*FPS
        shot = rows[cursor:end]
        for i, row in enumerate(shot, cursor):
            need(isinstance(row,tuple) and len(row) == 7 and type(row[0]) is int and
                 row[0] == i and row[1] == name, "invalid frame or non-contiguous shot")
            _, _, camera, selected, lamp, car, rotor = row
            need(bounded_tuple(camera,6) and abs(camera[1]) < math.pi/2 and camera[2] > 0,
                 "invalid camera orbit/distance/target")
            need(type(selected) is int and selected == light_id and bounded_tuple(lamp,4) and lamp[3] > 0,
                 "invalid light selector/position/gain")
            need(bounded_tuple(car,3) if "vehicle" in anchors else car is None,
                 "unexpected or malformed vehicle channel")
            need(number(rotor) if turns else rotor is None, "unexpected or malformed rotor channel")
        frame_counts[name] = len(shot)
        cursor = end
        for prev, cur in zip(shot,shot[1:]):
            for key,i in (("camera",2),("light",4),("car",5),("rotor",6)):
                transitions[key] += prev[i] != cur[i]
            # Renderer-independent editorial guardrails. Discontinuities across
            # hard cuts are intentional; teleporting between adjacent frames is not.
            need(abs(cur[2][0]-prev[2][0]) < .02 and abs(cur[2][1]-prev[2][1]) < .02 and
                 abs(math.log(cur[2][2])-math.log(prev[2][2])) < .02,
                 "discontinuous camera orbit/zoom")
            need(vehicle.magnitude(vehicle.sub(cur[2][3:],prev[2][3:])) <= 120.,
                 "discontinuous camera target")
            need(vehicle.magnitude(vehicle.sub(cur[4][:3],prev[4][:3])) <= 3. and
                 abs(cur[4][3]-prev[4][3]) < .03, "discontinuous light position/gain")
            if cur[5] is not None:
                # The native track peaks at about 2506 mm/s (105 mm/frame).
                need(vehicle.magnitude(vehicle.sub(cur[5],prev[5])) <= 120.,
                     "discontinuous vehicle channel")
        need(len({r[2][:3] for r in shot}) > 1 and len({r[4][:3] for r in shot}) > 1 and
             len({r[4][3] for r in shot}) > 1, "camera/light animation lane froze")
        if "vehicle" in anchors:
            need(len({r[5] for r in shot}) > 1, "vehicle channel missing or frozen")
        if turns:
            step = 2*math.pi*turns/(len(shot)-1)
            need(all(math.isclose(r[6],i*step,abs_tol=1e-10,rel_tol=0.) for i,r in enumerate(shot)),
                 "rotor channel missing or frozen, reversed, or discontinuous")
        if name == "car-follow":
            offset = vehicle.sub(shot[0][2][3:],shot[0][5])
            need(all(vehicle.magnitude(vehicle.sub(vehicle.sub(r[2][3:],r[5]),offset)) < 1e-7
                     for r in shot), "follow camera is detached from the vehicle")
    need(all(transitions[k] > 0 for k in ("camera","light","car","rotor")),
         "one or more independent story lanes never changed")
    need(len({next(r[2][3:] for r in rows if r[1]==name)
              for name in ("material-sweep","optical-traverse","rotor-detail")}) == 3,
         "detail shots do not have distinct camera targets")
    need(len({r[2][3:] for r in rows if r[1]=="car-follow"}) > 1, "follow camera did not move its target")
    return {
        "frames_planned": len(rows), "fps": FPS, "seconds": len(rows)/FPS, "delivery_dimensions": DIMENSIONS,
        "shot_frame_counts": dict(frame_counts), "cut_count": len(SHOTS)-1,
        "in_shot_frame_to_frame_motion_counts": dict(transitions),
        "scope": "dry_run_motion_coverage_not_native_sequence_or_framing",
        "render_launched": False, "render_qualified": False,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("original_inventory","candidate_archive","candidate_native_readback"):
        parser.add_argument(key, type=Path)
    p = parser.parse_args()
    settings = Path(__file__).with_name("evidence")/"opus-full-original-audit.json"
    try:
        pin_ = read(settings)["inventory_sha256"]
        need(hashlib.sha256(p.original_inventory.read_bytes()).hexdigest() == pin_, "untrusted source inventory")
        doc, features, _occ, meshes = inspect(p.candidate_archive)
        original = read(p.original_inventory)
        app, shot, framing = completeness(original,read(p.candidate_native_readback),doc,features,meshes)
        rows = plan_samples(shot["camera"],shot["job"]["options"]["lighting"]["area_lights"],
                            framing, original["bounds"]["min"][2])
        print(json.dumps({"scene":app,"storyboard":analyze_timeline(rows)},indent=2,allow_nan=False))
    except (Refused, KeyError, TypeError, IndexError, ValueError, OSError):
        parser.exit(2, "Opus scene or storyboard refused; check complete authored capture and stage.\n")


if __name__ == "__main__":
    main()
