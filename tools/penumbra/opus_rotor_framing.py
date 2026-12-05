#!/usr/bin/env python3
"""Conservative full-phase bound for the new Opus mechanical rotor station."""
import argparse
import hashlib
import json
from pathlib import Path

from opus_mesh_provenance import inspect
from opus_release_gates import Refused,need,read
from opus_storyboard_gate import (
    DIMENSIONS, analyze_timeline, classify_groups, completeness, plan_samples,
)
from opus_vehicle_native_check import bounds, plane, points


def envelope(station):
    """Anchor a full-phase bound to the captured stationary pedestal."""
    need(len(station)==25, "missing mechanical bodies")
    pedestal=[b for b in station if b["name"].endswith(": Stationary pedestal")]
    need(len(pedestal)==1, "wrong pedestal identity")
    lo,hi=bounds(pedestal[0])
    need(all(abs(a-z) < 1e-6 for a,z in zip((b-a for a,b in zip(lo,hi)),(72.,72.,7.8))),
         "wrong pedestal geometry")
    x,y=[(a+b)/2 for a,b in zip(lo,hi)][:2]
    base=lo[2]-.1
    # stations.rs mechanical(): fastener heads dominate the envelope.
    # Radial maximum is (27+18)+2.6. Thickness top is 8.5+32+7.5+2.2.
    # Each captured moving body must also be contained in this same envelope.
    lo,hi=(x-47.6,y-47.6,base),(x+47.6,y+47.6,base+50.2)
    for obj in station:
        if obj["name"].endswith((": Mechanical stage",": Stationary pedestal")):
            continue
        a,b=bounds(obj)
        need(all(p-1e-6<=q<=r<=s+1e-6 for p,q,r,s in zip(lo,a,b,hi)),
             "saved pose lies outside model-derived full-phase bound")
    return points(lo,hi)


def rotor_framing(rows,camera,corners):
    analyze_timeline(rows)
    shots={}
    for _, name, pose, _, _, _, phase in rows:
        if phase is None:
            continue
        yaw,pitch,distance,*target=pose
        p=plane(camera | dict(yaw=yaw,pitch=pitch,distance=distance,target=target),DIMENSIONS)
        margin=min(1.-max(abs(u),abs(v)) for u,v in map(p,corners))
        s=shots.setdefault(name,{"frames":0,"min_ndc_margin":margin})
        s["frames"]+=1
        s["min_ndc_margin"]=min(margin,s["min_ndc_margin"])
    valid=bool(shots) and min(s["min_ndc_margin"] for s in shots.values())>=0.
    return {"scope":"new_mechanical_station_swept_bounds_only_not_old_rotor_or_pixel_visibility",
            "timed_phase_frames":sum(s["frames"] for s in shots.values()),"shots":shots,"fits":valid}


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for key in ("original_inventory","candidate_archive","candidate_native_readback"):
        parser.add_argument(key,type=Path)
    p=parser.parse_args()
    evidence=Path(__file__).with_name("evidence")
    try:
        need(hashlib.sha256(p.original_inventory.read_bytes()).hexdigest()==
             read(evidence/"opus-full-original-audit.json")["inventory_sha256"],"untrusted source inventory")
        doc,features,_,meshes=inspect(p.candidate_archive)
        original,captures=read(p.original_inventory),read(p.candidate_native_readback)
        _,shot,role_bounds=completeness(original,captures,doc,features,meshes)
        mechanical=classify_groups(features)["mechanical"]
        station=[b for b in captures[0]["bodies"] if b["stable_target"]["feature"]==mechanical]
        camera=shot["camera"]
        rows=plan_samples(camera,shot["job"]["options"]["lighting"]["area_lights"],role_bounds,
                          original["bounds"]["min"][2])
        result=rotor_framing(rows,camera,envelope(station))
        print(json.dumps(result,indent=2,allow_nan=False))
        return 0 if result["fits"] else 1
    except (Refused, KeyError, TypeError, IndexError, ValueError, OSError):
        parser.exit(2,"Opus rotor framing refused; check the pinned saved scene and native capture.\n")


if __name__=="__main__":
    raise SystemExit(main())
