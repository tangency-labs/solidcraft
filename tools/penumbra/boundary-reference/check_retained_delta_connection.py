"""Check the point/spot reference against saved light positions and retained optics.

The known receiver probe lies on a forward transported ray, not on a
production receiver surface. Enumeration is bounded and intentionally
incomplete; no scene or material is edited and no image is emitted.
"""
import argparse
import collections
import json
import math
from pathlib import Path
import numpy as np

from boundary import Ray, Unresolved
from certified_bvh import CertifiedBvh
from continuation import Continuation
from optical_delta_connection import connect,incident_point_weight
from optical_finite_curved import snell
from run_retained_absorber import read_mesh,snapshot


def unit(v):
    v=np.asarray(v,dtype=float)
    return v/np.linalg.norm(v)


def direct_cone_excludes_bounds(glass, light):
    """Conservative diagnostic: a sphere surrounding the retained AABB
    lies strictly outside this light's direct emitted cone."""
    cone=light.get("cone")
    if cone is None:
        return False
    lo,hi=(f(glass,axis=(0,1)).astype(float) for f in (np.min,np.max))
    center=(lo+hi)*0.5
    scale=max(1.,np.max(np.abs(lo)),np.max(np.abs(hi)))
    radius=float(np.linalg.norm(hi-lo))*0.5+1e-10*scale
    delta=center-np.asarray(light["position_mm"],dtype=float)
    distance=float(np.linalg.norm(delta))
    if distance<=radius:
        return False
    off_axis=math.acos(float(np.clip(unit(cone["emitted_axis"])@delta/distance,-1.,1.)))
    margin=off_axis-math.asin(radius/distance)-cone["outer_half_angle_radians"]
    return margin>1e-8


def find(layout,panel,light,ior,*,with_candidate=False):
    origin=np.asarray(light["position_mm"],dtype=float)
    cone=light.get("cone")
    cone_axis=unit(cone["emitted_axis"]) if cone else None
    outer=math.cos(cone["outer_half_angle_radians"]) if cone else None
    inner=math.cos(cone["inner_half_angle_radians"]) if cone else None
    for target in panel:
        try:
            u=unit(target-origin)
            if cone is not None and float(u@cone_axis)<=outer:
                continue
            ray=Ray(origin,u)
            entry=layout.first_event(ray).event
            if entry is None or entry.kind!="glass-entry" or len(entry.hits)!=1:
                continue
            entered,*_=snell(u,unit(entry.hits[0].normal),1./ior)
            inside=Continuation.from_hit(ray,entry,entered,"transmit",layout.revision)
            exit=layout.first_event(inside.ray,continuation=inside).event
            if exit is None or exit.kind!="glass-exit" or len(exit.hits)!=1:
                continue
            out,*_=snell(entered,-unit(exit.hits[0].normal),ior)
            onward=Continuation.from_hit(inside.ray,exit,out,"transmit",layout.revision)
            if layout.finite_visibility(onward.ray,end=12,continuation=onward).state!="clear":
                continue
            receiver=onward.ray.at(12)
            c=connect(receiver,origin,exit.hits[0].triangle.vertices,entry.hits[0].triangle.vertices,ior)
            error=max(float(np.linalg.norm(np.asarray(c.entry)-np.asarray(exit.point,dtype=float))),
                      float(np.linalg.norm(np.asarray(c.exit)-np.asarray(entry.point,dtype=float))))
            if not error<=1e-7:
                raise ArithmeticError("independent reverse solver changed the retained glass path")
            kwargs={} if cone is None else dict(spot_axis=cone_axis,inner_cos=inner,outer_cos=outer)
            weight=incident_point_weight(c,-np.asarray(out),(.012,.009,.006),
                                        reference_mm=light["reference_distance_mm"],**kwargs)
            if not min(weight)>0.:
                raise ArithmeticError("qualified cone returned zero transport")
            if with_candidate:
                return error,(receiver,origin,exit.hits[0].triangle.vertices,entry.hits[0].triangle.vertices,ior)
            return error
        except (Unresolved,ValueError):
            continue
    return None


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("glass",type=Path)
    parser.add_argument("support",type=Path)
    parser.add_argument("saved_shot",type=Path)
    args=parser.parse_args()
    glass,support=read_mesh(args.glass),read_mesh(args.support)
    shot=json.loads(args.saved_shot.read_bytes())
    lights=shot["setup"]["job"]["options"]["lighting"]["punctual_lights"]
    if not 1<=len(lights)<=8:
        parser.error("unbounded delta source inventory")
    # Sample distributed triangle centroids without rebuilding optical geometry.
    panel=glass[np.linspace(0,len(glass)-1,num=min(len(glass),240),dtype=int)].mean(axis=1,dtype=float)
    direct_excluded=[direct_cone_excludes_bounds(glass,light) for light in lights]
    expected=None
    for reverse in [False,True]:
        layout=CertifiedBvh(*snapshot(glass,support,reverse,ior=1.54,sigma=(.012,.009,.006)))
        pairs=[(bool(light.get("cone")),None if excluded else find(layout,panel,light,1.54))
               for light,excluded in zip(lights,direct_excluded,strict=True)]
        qualified=[kind for kind,error in pairs if error is not None]
        if not qualified:
            raise ValueError("no point or spot path met this bounded reference's preconditions")
        if expected is not None and qualified!=expected:
            raise ValueError("primitive packing order changed the path inventory")
        expected=qualified
        counts=collections.Counter("spot" if kind else "point" for kind in qualified)
        print(json.dumps({"reverse":reverse,"witness_sources":counts,
                          "direct_cone_excluded":sum(direct_excluded),
                          "unresolved":len(lights)-len(qualified)-sum(direct_excluded),
                          "max_reverse_anchor_error_mm":max(e for _,e in pairs if e is not None)}),flush=True)


if __name__=="__main__":
    main()
