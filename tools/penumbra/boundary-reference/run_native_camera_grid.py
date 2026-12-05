"""Replay true WGSL camera addresses and exterior hits over a bounded BVH.

A camera fitted to a retained pair is not an authored camera or an image crop.
Firm comparisons use the exact CPU oracle on the native f32 primary ray.
"""
from collections import Counter
import json
import math
from pathlib import Path
import struct
import sys

import numpy as np

from boundary import Unresolved
from certified_bvh import CertifiedBvh
from optical_camera_grid import Camera, packet, synthetic
from probe_process import probe_process
from run_deferred_glass_wavefront import PATH_BYTES, path_ray
from run_retained_absorber import read_mesh, snapshot

MISS = 0xffffffff


def request(source, window, ordinal, geometry, tree):
    samples = packet(source, window, (ordinal,)).samples
    c = source.camera
    x, y, w, h = window
    uniform = bytearray(8016)
    for i, vector in enumerate((c.eye,c.right,c.up,c.back)):
        struct.pack_into("<4f",uniform,16*i,*vector,float(i==0 and c.perspective))
    struct.pack_into("<4I",uniform,112,w,h,c.seed,ordinal)
    struct.pack_into("<4I",uniform,128,1,0,1,0)
    struct.pack_into("<4I",uniform,7344,c.width,c.height,x,y)
    return (samples, bytes(uniform)+struct.pack("<2I",len(geometry)//144,len(tree)//32)
            +geometry+tree+bytes(8))


def verify(samples, layout, reply):
    n = len(samples)
    a, b = n*PATH_BYTES, n*PATH_BYTES+4*(n+1)
    if len(reply) != a+b or struct.unpack_from(f"<{n+1}I",reply,a) != (n,*range(n)):
        raise ValueError("native camera packet changed size or queue addresses")
    kinds = Counter()
    result = {}
    per_pixel = {}
    worst = {"origin_mm":0., "direction":0., "hit_mm":0.}
    for i, reference in enumerate(samples):
        first = reply[i*PATH_BYTES:(i+1)*PATH_BYTES]
        traced = reply[b+i*PATH_BYTES:b+(i+1)*PATH_BYTES]
        rng, old_hit, shadow, diag = struct.unpack_from("<4I", first, 144)
        touched, face, pending, error = struct.unpack_from("<4I", traced, 144)
        if ((rng,old_hit,shadow,diag) != (reference.post_primary_rng,MISS,0,0)
                or (touched,pending,error)!=(rng,0,0) or first[:64]!=traced[:64]
                or first[128:144]!=bytes(16) or traced[160:]!=bytes(16)):
            raise ValueError("native camera path changed sample lineage or exterior state")
        native = path_ray(first)
        for actual, expected, key, tolerance in (
                (native.origin, reference.ray.origin, "origin_mm",
                 max(2e-6, 8e-7*max(map(abs, reference.ray.origin)))),
                (native.direction, reference.ray.direction, "direction", 6e-7)):
            delta = max(abs(float(x-y)) for x,y in zip(actual,expected,strict=True))
            if not math.isfinite(delta) or delta>tolerance:
                raise ValueError(f"native camera {key} error {delta} exceeds {tolerance}")
            worst[key] = max(worst[key],delta)
        try:
            event = layout.first_event(native).event
        except Unresolved:
            kind = "oracle-refusal"
        else:
            if event is None:
                if face != MISS:
                    raise ValueError("native false hit in camera grid")
                kind = "miss"
            else:
                ids = {h.triangle.primitive for h in event.hits}
                if face not in ids or event.kind not in {"glass-entry","opaque-reflection"}:
                    raise ValueError("native exterior hit disagrees with exact first event")
                distance = struct.unpack_from("<f",traced,76)[0]
                target = float(event.hits[0].t)
                diff = abs(distance-target)
                if not math.isfinite(diff) or diff>max(6e-5,8e-6*target):
                    raise ValueError("native exterior hit distance disagrees with exact first event")
                worst["hit_mm"] = max(worst["hit_mm"],diff)
                kind = event.kind
        kinds[kind] += 1
        per_pixel[reference.film_index] = kind
        result[reference.film_index]=(first,traced)
    return kinds, worst, result, per_pixel


def launch(exe, source, window, ordinal, geometry, tree, layout):
    samples, raw = request(source,window,ordinal,geometry,tree)
    with probe_process([exe,"--camera-grid"]) as p:
        reply, _ = p.communicate(raw,timeout=55)
        if p.returncode!=0:
            raise RuntimeError("native camera grid probe failed")
    return verify(samples,layout,reply)


def fitted(glass,opaque,perspective):
    points=np.concatenate((glass,opaque)).reshape(-1,3)
    low,high=points.min(axis=0).astype(float),points.max(axis=0).astype(float)
    center=(low+high)*.5
    radius=float(np.linalg.norm(high-low))*.5
    if not math.isfinite(radius) or radius<=0.:
        raise ValueError("invalid fit extent")
    back=np.array((0.55,-0.75,1.)) if perspective else np.array((0.,0.,1.))
    back=back/np.linalg.norm(back)
    right=np.cross((0.,1.,0.),back)
    right=right/np.linalg.norm(right)
    up=np.cross(back,right)
    eye=center+back*radius*3
    vectors = tuple(tuple(map(float,v)) for v in (eye,right*1.1*radius,up*.95*radius,
                                                  back*(3*radius if perspective else 1)))
    return synthetic(Camera(12,10,*vectors,perspective,1371))


def category_digest(per_pixel):
    """Private fixture comparisons need no ray positions or film output."""
    import hashlib
    raw = json.dumps(sorted(per_pixel.items()),separators=(",",":")).encode()
    return hashlib.sha256(raw).hexdigest()


def main():
    exe, gmesh, omesh=map(Path,sys.argv[1:])
    glass,opaque=read_mesh(gmesh),read_mesh(omesh)
    reference={}
    for reverse in (False,True):
        geometry,tree=snapshot(glass,opaque,reverse)
        layout=CertifiedBvh(geometry,tree)
        for perspective in (False,True):
            source=fitted(glass,opaque,perspective)
            for ordinal in (0,7):
                kinds,worst,full,per_pixel=launch(exe,source,(0,0,12,10),ordinal,geometry,tree,layout)
                _,_,cut,_=launch(exe,source,(3,2,7,5),ordinal,geometry,tree,layout)
                if any(full[k]!=v for k,v in cut.items()):
                    raise ValueError("regional native replay differs bytewise from full grid")
                key=(perspective,ordinal)
                if reverse and reference[key]!=per_pixel:
                    raise ValueError("reversing packed order changed exact event categories")
                reference.setdefault(key,per_pixel)
                print(json.dumps(dict(reverse=reverse,perspective=perspective,ordinal=ordinal,
                                      events=dict(kinds),crop_equal=len(cut),max_abs=worst,
                                      event_map_sha256=category_digest(per_pixel))),flush=True)


if __name__=="__main__":
    main()
