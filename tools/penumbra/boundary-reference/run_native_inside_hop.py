"""Compare the first in-glass candidate against exact owned continuation.

The nominal GPU result is diagnostic; never shades the second event. Keep
the complete retained pair and only consume the proven zero-distance source.
"""
from collections import Counter
from fractions import Fraction
from math import gcd,lcm
import json
from pathlib import Path
import struct

from boundary import Unresolved,cross,dot
from certified_bvh import CertifiedBvh
from owned_glass_exit import _owned_start
from probe_process import probe_process
from run_deferred_glass_wavefront import PATH_BYTES,path_ray
from run_native_camera_grid import fitted,request,verify,verify_bounce
from run_retained_absorber import read_mesh,snapshot
from transport_history import Step


def plane_key(vertices):
    """Primitive integer plane equation from exact f32 coordinates."""
    a,b,c=(tuple(map(Fraction,v)) for v in vertices)
    u=tuple(y-x for x,y in zip(a,b,strict=True))
    v=tuple(y-x for x,y in zip(a,c,strict=True))
    n=cross(u,v)
    if not any(n):
        raise ValueError("degenerate diagnostic plane")
    equation=(*n,-dot(n,a))
    denominator=lcm(*(q.denominator for q in equation))
    ints=tuple(int(q*denominator) for q in equation)
    common=gcd(*ints)
    if next(k for k in ints if k)<0:
        common=-common
    return tuple(k//common for k in ints)


def exact_plane_ids(geometry):
    # The historic two-ray qualifier deliberately used one token for its
    # shell because it authorizes the return via exact proof. That placeholder
    # would make the ordinary candidate loop skip every curved exit.
    out=bytearray(geometry)
    planes={}
    for pos in range(0,len(out),144):
        t=struct.unpack_from("<36f",out,pos)
        if t[35]<=0.:
            continue
        key=plane_key(tuple(t[i:i+3] for i in (0,4,8)))
        token=planes.setdefault((t[3],key),len(planes)+1)
        struct.pack_into("<f",out,pos+64,token)
    return bytes(out)



def compare(samples, layout, reply):
    n=len(samples)
    base_len=2*n*PATH_BYTES+4*(1+n)
    tail=reply[base_len:]
    k=struct.unpack_from("<I",tail,n*PATH_BYTES)[0]
    split=n*PATH_BYTES+4*(1+k)
    if k>n or len(tail)!=split+n*PATH_BYTES:
        raise ValueError("invalid nominal continuation receipt shape")
    _,_,base,kinds=verify(samples,layout,reply[:base_len])
    bounces,paths=verify_bounce(samples,layout,base,kinds,tail[:split])
    counts=Counter()
    for i,sample in enumerate(samples):
        outcome,path,queued=paths[sample.film_index]
        next_=tail[split+i*PATH_BYTES:split+(i+1)*PATH_BYTES]
        if not queued and next_!=path:
            raise ValueError("the next intersect changed a terminal camera path")
        if outcome!="transmit":
            continue
        if not queued:
            raise ValueError("inside-glass path disappeared from native queue")
        cam=path_ray(base[sample.film_index][0])
        retained=path_ray(path)
        # Bind the original face and direction, not a later GPU candidate.
        face=struct.unpack_from("<I",path,148)[0]
        if next_[:64]!=path[:64] or next_[128:148]!=path[128:148] or next_[160:]!=path[160:]:
            raise ValueError("intersect changed the origin, RNG, throughput or occupied medium")
        try:
            carry,_=_owned_start(layout,cam,(Step((face,),"transmit",retained.direction),),retained,1,8192)
            v=layout.finite_visibility(carry.ray,end=2**20,continuation=carry)
        except Unresolved:
            counts["oracle-refusal"]+=1
            continue
        if v.state=="opaque-blocked":
            kind,hits="support-first",v.blocker
        elif v.event is not None and v.event.kind=="glass-exit":
            kind,hits="exit-first",v.event.hits
        else:
            counts["oracle-no-forward-proof"]+=1
            continue
        if len(hits)!=1:
            counts["oracle-ambiguous"]+=1
            continue
        candidate=struct.unpack_from("<I",next_,148)[0]
        error=struct.unpack_from("<I",next_,156)[0]
        counts[kind]+=1
        counts[kind+("-nominal-agrees" if candidate==hits[0].triangle.primitive and not error
                     else "-nominal-differs")]+=1
    if sum(counts[x] for x in ("support-first","exit-first","oracle-refusal",
                               "oracle-no-forward-proof","oracle-ambiguous"))!=bounces.get("transmit",0):
        raise ValueError("an inside-glass path was not accounted for")
    return counts


def main():
    from argparse import ArgumentParser

    parser=ArgumentParser(description=__doc__)
    parser.add_argument("executable",type=Path)
    parser.add_argument("glass",type=Path)
    parser.add_argument("support",type=Path)
    parser.add_argument("--legacy-plane-control",action="store_true")
    parser.add_argument("--sobol",action="store_true")
    args=parser.parse_args()
    exe,gmesh,omesh=args.executable,args.glass,args.support
    legacy=args.legacy_plane_control
    sampler="sobol" if args.sobol else "pcg"
    glass,opaque=read_mesh(gmesh),read_mesh(omesh)
    for reverse in (False,True):
        geometry,tree=snapshot(glass,opaque,reverse)
        if not legacy:
            geometry=exact_plane_ids(geometry)
        layout=CertifiedBvh(geometry,tree)
        for perspective in (False,True):
            source=fitted(glass,opaque,perspective,sampler)
            for ordinal in (0,7):
                samples,body=request(source,(0,0,12,10),ordinal,geometry,tree)
                with probe_process([exe,"--camera-hop"]) as p:
                    reply,_=p.communicate(body,timeout=55)
                    if p.returncode!=0:
                        raise RuntimeError("native inside candidate probe failed")
                counts=compare(samples,layout,reply)
                print(json.dumps(dict(reverse=reverse,perspective=perspective,ordinal=ordinal,
                                      inside=dict(counts))),flush=True)


if __name__=="__main__":
    main()
