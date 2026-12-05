#!/usr/bin/env python3
"""Check an isolated car join against the measured saved-geometry envelope."""
import argparse
import hashlib
import json
import math
from pathlib import Path

from opus_mesh_provenance import inspect
from opus_release_gates import Refused,need,read
from opus_vehicle_join_reference import configure
from opus_vehicle_native_check import compose
import opus_v_vehicle as vehicle


def clearance(route, measured_sampled_gap):
    start,end,raw,corrected,bound = configure(route)
    need(type(measured_sampled_gap) in (float,int) and math.isfinite(measured_sampled_gap)
         and measured_sampled_gap >= 0., "invalid authored baseline")
    # Axis-wise gap against any static body can shrink by no more than
    # the translation magnitude. This preserves the *sampled* baseline only.
    lower = measured_sampled_gap - bound
    need(lower>3., "join correction does not preserve sampled guard clearance")
    times = [0.]
    for s in route:
        times.append(times[-1]+s.duration)
    local = [0.,0.,0.]
    for window in (start-.05,end):
        for i in range(1201):
            t=window+.05*i/1200
            d=vehicle.sub(corrected(t),raw(t))
            for j,axis in enumerate(vehicle.sample_chassis(route,times,t)[1:]):
                local[j]=max(local[j],abs(vehicle.dot(d,axis)))
    # An informative gate on how much the existing chassis proxy is moved
    # relative to its local ground normal. Pose/height is not wheel contact.
    need(local[2]<.1, "sampled chassis normal displacement exceeds 0.1 mm")
    return dict(measured_sampled_baseline_gap_mm=measured_sampled_gap,
                conservative_corrected_sampled_gap_lower_mm=lower,
                global_translation_bound_mm=bound,
                sampled_local_forward_delta_mm=local[0],
                sampled_local_lateral_delta_mm=local[1],
                sampled_local_up_delta_mm=local[2],
                spring_or_tire_contact_qualified=False,
                continuous_collision_qualified=False)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    for key in ("source_inventory","candidate_archive","candidate_native_readback"):
        parser.add_argument(key,type=Path)
    p=parser.parse_args()
    evidence=Path(__file__).with_name("evidence")
    try:
        need(hashlib.sha256(p.source_inventory.read_bytes()).hexdigest()==
             read(evidence/"opus-full-original-audit.json")["inventory_sha256"],"untrusted source inventory")
        _,features,_,_=inspect(p.candidate_archive)
        native=compose(read(p.source_inventory),read(p.candidate_native_readback),features,
                       read(evidence/"opus-v-perimeter-circuit.json"))
        r=clearance(vehicle.circuit(),native["min_sampled_car_axis_gap_mm"])
        print(json.dumps(r | {"native_clearance_intervals":native["poses_and_clearance_intervals"],
                              "native_obstacles":native["source_obstacles_and_stations"]},indent=2,allow_nan=False))
    except (Refused, KeyError, TypeError, IndexError, ValueError, OSError):
        parser.exit(2,"Opus join clearance refused; check the pinned saved scene and native capture.\n")


if __name__=="__main__":
    main()
