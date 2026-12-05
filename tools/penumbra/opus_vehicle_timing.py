#!/usr/bin/env python3
"""Check Opus car flight/loop visibility against any 24-fps editorial phase."""
import argparse
import json
import math

from opus_release_gates import Refused, need
import opus_v_vehicle as vehicle


def timing(route, fps=24):
    need(type(fps) is int and fps > 0, "invalid editorial frame rate")
    times = [0.]
    for s in route:
        need(math.isfinite(s.duration) and s.duration > 0., "invalid segment duration")
        times.append(times[-1]+s.duration)
    flights = [i for i,s in enumerate(route) if s.airborne]
    need(len(flights)==1 and 0 < flights[0] < len(route)-1, "expected one joined ballistic flight")
    i = flights[0]
    start, end = times[i:i+2]
    duration = end - start
    need(math.floor(duration*fps)>=2, "fewer than two guaranteed airborne editorial samples")
    pos = lambda t: vehicle.sample_chassis(route,times,t)[0]
    # The quadratic check uses interior off-LUT samples. Shifting or dropping
    # a phase in a saved frame sequence cannot hide an invalid time parameter.
    t = duration / 10.
    q = [pos(start+j*t) for j in range(1,10)]
    max_residual = max(vehicle.magnitude(vehicle.sub(
        vehicle.scale(vehicle.add(vehicle.sub(c,vehicle.scale(b,2)),a),1./t**2),
        (0.,0.,-vehicle.GRAVITY))) for a,b,c in zip(q,q[1:],q[2:]))
    need(max_residual < 1e-4, "chassis ballistic acceleration mismatch")
    dt = min(1e-5,t*.01)
    joins = []
    for boundary in (start,end):
        before, at, after = pos(boundary-dt),pos(boundary),pos(boundary+dt)
        left = vehicle.scale(vehicle.sub(at,before),1./dt)
        right = vehicle.scale(vehicle.sub(after,at),1./dt)
        joins.append(vehicle.magnitude(vehicle.sub(left,right)))
    loop_exposure = {}
    for j,s in enumerate(route):
        if not s.phase.startswith("loop"):
            continue
        # Sample the contiguous inverted interval around the top.
        # Dense continuity sampling guards phase warps; this is not a contact solver.
        # The sampled period is measured separately for each loop.
        span = [s.duration*k/240 for k in range(241)
                if vehicle.sample_chassis(route,times,times[j]+s.duration*k/240)[3][2] < -.25]
        need(len(span)>1 and math.floor((span[-1]-span[0])*fps)>=1,
             "loop inversion not visible at the editorial frame rate")
        need(len(span) == round((span[-1]-span[0])*240/s.duration)+1,
             "loop inversion interval fragmented")
        loop_exposure[s.phase] = math.floor((span[-1]-span[0])*fps)
    need(set(loop_exposure)=={"loop_copper","loop_violet"}, "missing intended loop")
    return dict(fps=fps, duration_airborne_s=duration,
                guaranteed_airborne_samples=math.floor(duration*fps),
                sampled_inverted_frames=loop_exposure, gravity_residual_mm_s2=max_residual,
                estimated_boundary_velocity_delta_mm_s=joins,
                scope="editorial_timing_and_ballistic_chassis_not_contact_dynamics")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--layout",choices=("perimeter","overhead"), default="perimeter")
    parser.add_argument("--fps",type=int,default=24)
    p = parser.parse_args()
    try:
        print(json.dumps(timing(vehicle.circuit(p.layout),p.fps),indent=2,allow_nan=False))
    except Refused as e:
        parser.exit(1,f"Refused: {e}\n")


if __name__ == "__main__":
    main()
