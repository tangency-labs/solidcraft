#!/usr/bin/env python3
"""Isolated C1 sprung-chassis join proposal; does not change the exported route."""
import math

import opus_v_vehicle as vehicle
from opus_release_gates import need


def estimate_velocity(pos, t, direction, h=1e-7):
    """Second-order one-sided derivative without crossing the join."""
    p, a, b = [pos(t+direction*i*h) for i in range(3)]
    return vehicle.scale(vehicle.add(vehicle.add(vehicle.scale(p,-3),vehicle.scale(a,4)),
                                     vehicle.scale(b,-1)),direction/(2*h))


def configure(route, window_s=.05):
    times=[0.]
    for seg in route:
        times.append(times[-1]+seg.duration)
    flights=[i for i,seg in enumerate(route) if seg.airborne]
    need(len(flights)==1 and 0 < flights[0] < len(route)-1,"expected one interior jump")
    i=flights[0]
    need(math.isfinite(window_s) and 0 < window_s <= min(route[i-1].duration,route[i+1].duration),
         "join correction must stay on the neighboring ramps")
    start,end=times[i:i+2]
    base=lambda t: vehicle.sample_chassis(route,times,t)[0]
    delta=lambda t: vehicle.sub(estimate_velocity(base,t,1),estimate_velocity(base,t,-1))
    takeoff,landing=delta(start),vehicle.scale(delta(end),-1)
    def corrected(t):
        p=base(t)
        if start-window_s < t < start:
            x=(t-(start-window_s))/window_s
            return vehicle.add(p,vehicle.scale(takeoff,window_s*x*x*(x-1.)))
        if end < t < end+window_s:
            x=(t-end)/window_s
            return vehicle.add(p,vehicle.scale(landing,window_s*x*(1.-x)**2))
        return p
    # Cubic shape extrema are at 1/3 and 2/3 respectively: exact
    # global displacement bound, independent of sample spacing.
    bound=window_s*4./27.*max(map(vehicle.magnitude,(takeoff,landing)))
    return start,end,base,corrected,bound


def report(route):
    start,end,base,corrected,bound=configure(route)
    def discontinuities(position):
        return [vehicle.magnitude(vehicle.sub(estimate_velocity(position,t,1,2e-7),
                                               estimate_velocity(position,t,-1,2e-7))) for t in (start,end)]
    return dict(raw_velocity_delta_mm_s=discontinuities(base),
                corrected_velocity_delta_mm_s=discontinuities(corrected),
                exact_translation_bound_mm=bound,
                scope="isolated_chassis_translation_reference_not_exported_or_collision_certified")
