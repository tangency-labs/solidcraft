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
from run_retained_absorber import SIGMA, read_mesh, snapshot

MISS = 0xffffffff


def request(source, window, ordinal, geometry, tree):
    samples = packet(source, window, (ordinal,)).samples
    c = source.camera
    x, y, w, h = window
    uniform = bytearray(8016)
    for i, vector in enumerate((c.eye,c.right,c.up,c.back)):
        struct.pack_into("<4f",uniform,16*i,*vector,float((i==0 and c.perspective) or (i==1 and c.sampler=="sobol")))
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


def dielectric_step(state, incoming, normal, ior):
    """Independent double-precision Fresnel decision and Snell or reflection."""
    state = (state*747796405+2891336453)&0xffffffff
    word = (((state>>((state>>28)+4))^state)*277803737)&0xffffffff
    draw = ((word^(word>>22))>>8)/2**24
    n = np.asarray(normal,dtype=np.float64)
    n /= np.linalg.norm(n)
    v = np.asarray(incoming,dtype=np.float64)
    ci = min(1.,-float(np.dot(v,n)))
    if ci<=0.:
        raise ValueError("the incoming direction does not enter the nominated face")
    eta = 1./ior
    ct = math.sqrt(1.-eta*eta*(1.-ci*ci))
    rs = (ci-ior*ct)/(ci+ior*ct)
    rp = (ior*ci-ct)/(ior*ci+ct)
    transmitted = draw>=.5*(rs*rs+rp*rp)
    direction = (eta*v+(eta*ci-ct)*n if transmitted else v+2.*ci*n)
    direction /= np.linalg.norm(direction)
    return state,direction,transmitted,eta*eta if transmitted else 1.


def verify_bounce(samples, layout, base, per_pixel, tail, *, ior=1.52, sigma=SIGMA):
    n = len(samples)
    end = n*PATH_BYTES
    if len(tail) < end+4:
        raise ValueError("short native shade receipt")
    active = struct.unpack_from("<I",tail,end)[0]
    if active>n or len(tail)!=end+4*(1+active):
        raise ValueError("invalid native continuation queue length")
    ids = set(struct.unpack_from(f"<{active}I",tail,end+4))
    if len(ids)!=active or any(i>=n for i in ids):
        raise ValueError("duplicate or foreign native continuation ID")
    counts = Counter()
    continuations = {}
    ior=struct.unpack("<f",struct.pack("<f",ior))[0]
    medium_expected=struct.unpack("<3f",struct.pack("<3f",*sigma))
    for i, sample in enumerate(samples):
        k=sample.film_index
        first,hit=base[k]
        shaded=tail[i*PATH_BYTES:(i+1)*PATH_BYTES]
        rng,face,shadow,error=struct.unpack_from("<4I",shaded,144)
        owner,guide=struct.unpack_from("<f",shaded,172)[0],struct.unpack_from("<f",shaded,60)[0]
        all_values=struct.unpack_from("<36f",shaded)
        medium=struct.unpack_from("<3f",shaded,160)
        if (error or shadow or face!=struct.unpack_from("<I",hit,148)[0]
                or not all(math.isfinite(x) for x in (*all_values,*medium,owner,guide))):
            raise ValueError("native shade changed the first hit or produced an invalid state")
        kind=per_pixel[k]
        if kind=="miss":
            if shaded!=hit or i in ids:
                raise ValueError("an empty exterior ray continued or accumulated")
            outcome="miss"
        elif kind=="glass-entry":
            native=path_ray(first)
            event=layout.first_event(native).event
            normal=next(h.normal for h in event.hits if h.triangle.primitive==face)
            state,direction,transmit,gain=dielectric_step(sample.post_primary_rng,native.direction,normal,ior)
            out=path_ray(shaded)
            if (i not in ids or owner!=float(transmit) or guide!=1.
                    or rng!=state or struct.unpack_from("<f",shaded,12)[0]!=1.
                    or medium!=(medium_expected if transmit else (0.,0.,0.))):
                raise ValueError("glass continuation changed its queue, RNG or medium owner")
            delta=max(abs(a-b) for a,b in zip(out.direction,direction,strict=True))
            if delta>2e-6 or max(abs(v-gain) for v in struct.unpack_from("<3f",shaded,32))>2e-6:
                raise ValueError("native glass continuation disagrees with Fresnel/Snell oracle")
            anchor_error = max(abs(x-y) for x,y in zip(event.point,out.origin,strict=True))
            if anchor_error>6e-5:
                raise ValueError(f"native continuation escaped the exact entry anchor: "
                                 f"sample {sample.ordinal}, film pixel {sample.film_index}, "
                                 f"error {float(anchor_error):.9g} mm")
            outcome="transmit" if transmit else "reflect"
        elif kind=="opaque-reflection":
            if owner!=0. or guide!=1. or struct.unpack_from("<f",shaded,12)[0]!=2.:
                raise ValueError("exterior opaque hit entered glass or lost its primary owner")
            outcome="opaque-continuation" if i in ids else "opaque-terminal"
        else:
            raise ValueError("an uncertified first hit may not count as a qualified continuation")
        counts[outcome]+=1
        continuations[k]=(outcome,shaded,i in ids)
    return counts,continuations


def launch(exe, source, window, ordinal, geometry, tree, layout):
    samples, raw = request(source,window,ordinal,geometry,tree)
    with probe_process([exe,"--camera-bounce"]) as p:
        reply, _ = p.communicate(raw,timeout=55)
        if p.returncode!=0:
            raise RuntimeError("native camera grid probe failed")
    split=2*len(samples)*PATH_BYTES+4*(1+len(samples))
    kinds,worst,base,per_pixel=verify(samples,layout,reply[:split])
    bounces,continuations=verify_bounce(samples,layout,base,per_pixel,reply[split:])
    return kinds,worst,base,per_pixel,bounces,continuations


def fitted(glass,opaque,perspective,sampler="pcg"):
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
    return synthetic(Camera(12,10,*vectors,perspective,1371,sampler))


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
                kinds,worst,full,per_pixel,bounces,continued=launch(exe,source,(0,0,12,10),ordinal,geometry,tree,layout)
                _,_,cut,_,_,continued_cut=launch(exe,source,(3,2,7,5),ordinal,geometry,tree,layout)
                if (any(full[k]!=v for k,v in cut.items()) or
                        any(continued[k]!=v for k,v in continued_cut.items())):
                    raise ValueError("regional native replay differs bytewise from full grid")
                key=(perspective,ordinal)
                if reverse and reference[key]!=(per_pixel,{k:v[0] for k,v in continued.items()}):
                    raise ValueError("reversing packed order changed exact event categories")
                reference.setdefault(key,(per_pixel,{k:v[0] for k,v in continued.items()}))
                print(json.dumps(dict(reverse=reverse,perspective=perspective,ordinal=ordinal,
                                      events=dict(kinds),crop_equal=len(cut),max_abs=worst,
                                      event_map_sha256=category_digest(per_pixel),bounces=dict(bounces),
                                      bounce_map_sha256=category_digest({k:v[0] for k,v in continued.items()}))),flush=True)


if __name__=="__main__":
    main()
