"""Execute a certified mixed exit/support batch for actual camera paths."""
import argparse
from collections import Counter
import json
import math
from pathlib import Path
import struct

import numpy as np

from certified_bvh import CertifiedBvh
from optical_medium_distance import distance_words
from owned_glass_exit import _owned_start,certify_owned_absorption,certify_owned_exit
from probe_process import probe_process
from run_deferred_glass_wavefront import PATH_BYTES,encode_owned_exit,path_ray,read_exact
from run_native_camera_grid import fitted,request,verify,verify_bounce
from run_native_inside_hop import exact_plane_ids
from run_retained_absorber import SIGMA,read_mesh,reference_mirror,snapshot
from transport_history import Step

CAP=128
EPOCH=719


def exact_answers(samples,layout,base,paths,parked):
    answers=bytearray(CAP*128)
    expected={}
    for i,sample in enumerate(samples):
        state,epoch,ordinal,pixel,source,owner,_,why=struct.unpack_from("<8I",parked,16+32*i)
        outcome,retained,_=paths[sample.film_index]
        if outcome!="transmit":
            if state: raise ValueError("outside ray incorrectly parked")
            continue
        if (state,epoch,ordinal,pixel,owner,why)!=(1,EPOCH,sample.ordinal,sample.film_index,0x3f800000,2):
            raise ValueError("wrong live optical ticket")
        prior=path_ray(retained)
        incoming=path_ray(base[sample.film_index][0])
        step=(Step((source,),"transmit",prior.direction),)
        carry,_=_owned_start(layout,incoming,step,prior,1,8192)
        visit=layout.finite_visibility(carry.ray,end=2**20,continuation=carry)
        if visit.state=="opaque-blocked" and len(visit.blocker)==1:
            stop=certify_owned_absorption(layout,incoming,step,prior,1,visit.blocker[0].triangle.primitive)
            proof,mm,mode=stop.intersection,stop.physical_distance_mm,3
        else:
            proof=certify_owned_exit(layout,incoming,step,prior,1)
            t=visit.event.hits[0].t
            _,_,bits=distance_words(carry.ray,t,t)
            mm,mode=struct.unpack("<f",struct.pack("<I",bits))[0],5
        raw=bytearray(encode_owned_exit(proof,epoch=epoch,sample=ordinal,pixel=pixel,
                                           source_slot=source,hit_slot=proof.primitive))
        struct.pack_into("<I",raw,28,mode)
        struct.pack_into("<f",raw,92,mm)
        answers[128*i:128*(i+1)]=raw
        expected[i]=(proof,mm,mode)
    return answers,expected


def fresnel_exit(incoming,normal,state,ior=1.52):
    n=np.asarray(normal,dtype=float)
    n/=np.linalg.norm(n)
    v=np.asarray(incoming,dtype=float)
    ci=float(np.clip(np.dot(v,n),0,1))
    ior=struct.unpack("<f",struct.pack("<f",ior))[0]
    st2=ior*ior*(1.-ci*ci)
    state=(state*747796405+2891336453)&0xffffffff
    word=(((state>>((state>>28)+4))^state)*277803737)&0xffffffff
    draw=((word^(word>>22))>>8)/2**24
    crosses=False
    if st2<1.:
        ct=math.sqrt(1.-st2)
        rs=(ior*ci-ct)/(ior*ci+ct)
        rp=(ci-ior*ct)/(ci+ior*ct)
        crosses=draw>=.5*(rs*rs+rp*rp)
    d=ior*(v-ci*n)+ct*n if crosses else v-2.*ci*n
    return state,d/np.linalg.norm(d),0. if crosses else 1.,ior**2 if crosses else 1.


def verify_second(samples,paths,geometry,expected,final,ids, *, ior=1.52, sigma=SIGMA):
    if sorted(ids)!=sorted(expected):
        raise ValueError("second shade double-enqueued, lost or misaddressed a continuation")
    counts=Counter()
    for i,sample in enumerate(samples):
        _,before,_=paths[sample.film_index]
        after=final[i*PATH_BYTES:(i+1)*PATH_BYTES]
        if i not in expected:
            if after!=before: raise ValueError("second shade touched an exterior path")
            continue
        proof,mm,mode=expected[i]
        ray=path_ray(before)
        state=struct.unpack_from("<I",before,144)[0]
        if mode==3:
            d,gain=reference_mirror(ray.direction,geometry,proof.primitive,ior)
            owner=1.
            counts["controlled-support-reflection"]+=1
        else:
            t=struct.unpack_from("<36f",geometry,144*proof.primitive)
            a,b,c=(np.array(t[j:j+3]) for j in (0,4,8))
            state,d,owner,gain=fresnel_exit(ray.direction,np.cross(b-a,c-a),state,ior)
            gain=(gain,)*3
            counts["exits-to-air" if owner==0. else "reflected-inside"]+=1
        if (struct.unpack_from("<4I",after,144)!=(state,proof.primitive,0,0)
                or struct.unpack_from("<f",after,172)[0]!=owner
                or struct.unpack_from("<3f",after)!=proof.endpoint.hi
                or struct.unpack_from("<3f",after,128)!=proof.endpoint.lo):
            raise ValueError("second shade changed ownership, source or exact boundary anchor")
        if max(abs(x-y) for x,y in zip(struct.unpack_from("<3f",after,16),d,strict=True))>3e-6:
            raise ValueError("second shade direction disagrees with independent optics")
        extinction=struct.unpack("<3f",struct.pack("<3f",*sigma))
        want=[v*g*math.exp(-s*mm) for v,g,s in zip(struct.unpack_from("<3f",before,32),gain,extinction,strict=True)]
        if max(abs(x-y) for x,y in zip(struct.unpack_from("<3f",after,32),want,strict=True))>3e-6:
            raise ValueError("second shade used the wrong physical extinction or surface energy")
    return counts


def launch(exe,source,ordinal,geometry,tree,layout,corrupt=None, *, ior=1.52, sigma=SIGMA):
    samples,body=request(source,(0,0,12,10),ordinal,geometry,tree)
    n=len(samples)
    base_len=2*n*PATH_BYTES+4*(1+n)
    bank=16+32*CAP
    with probe_process([exe,"--camera-owned"]) as p:
        p.stdin.write(body)
        p.stdin.flush()
        _,_,base,kinds=verify(samples,layout,read_exact(p.stdout,base_len))
        shaded=read_exact(p.stdout,n*PATH_BYTES)
        count=read_exact(p.stdout,4)
        queue=read_exact(p.stdout,4*struct.unpack("<I",count)[0])
        _,paths=verify_bounce(samples,layout,base,kinds,shaded+count+queue,ior=ior,sigma=sigma)
        parked=read_exact(p.stdout,bank)
        answers,expected=exact_answers(samples,layout,base,paths,parked)
        if corrupt is not None:
            if len(expected)<2: raise ValueError("control does not exercise a mixed reply")
            # Invalidate the last reply; earlier valid slots must not be used.
            pos=128*max(expected)
            if corrupt=="stale":
                struct.pack_into("<I",answers,pos,EPOCH-1)
            elif corrupt=="wrong-pixel":
                pixel=struct.unpack_from("<I",answers,pos+8)[0]
                struct.pack_into("<I",answers,pos+8,pixel+1)
            elif corrupt=="zero-travel":
                struct.pack_into("<I",answers,pos+92,0)
            else:
                raise ValueError("unknown corrupt reply control")
        p.stdin.write(answers)
        p.stdin.flush()
        claimed=read_exact(p.stdout,bank)
        installed=read_exact(p.stdout,n*PATH_BYTES)
        if corrupt is not None:
            if claimed!=parked or installed!=shaded or p.communicate(timeout=10)[0] or p.returncode:
                raise ValueError(f"{corrupt} reply partially committed the batch")
            return Counter()
        if any(struct.unpack_from("<I",claimed,16+32*i)[0]!=2 for i in expected):
            raise ValueError("an independently owned batch was not accepted")
        final=read_exact(p.stdout,n*PATH_BYTES)
        count=struct.unpack("<I",read_exact(p.stdout,4))[0]
        ids=struct.unpack(f"<{count}I",read_exact(p.stdout,4*count))
        if p.communicate(timeout=10)[0] or p.returncode:
            raise ValueError("unexpected mixed ownership output")
        return verify_second(samples,paths,geometry,expected,final,ids,ior=ior,sigma=sigma)


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("executable",type=Path)
    p.add_argument("glass",type=Path)
    p.add_argument("support",type=Path)
    p.add_argument("--glass-ior",type=float,default=1.52)
    p.add_argument("--glass-extinction",type=float,nargs=3,default=SIGMA)
    args=p.parse_args()
    optics=dict(ior=args.glass_ior,sigma=args.glass_extinction)
    glass,opaque=read_mesh(args.glass),read_mesh(args.support)
    for reverse in (False,True):
        geometry,tree=snapshot(glass,opaque,reverse,**optics)
        geometry=exact_plane_ids(geometry)
        layout=CertifiedBvh(geometry,tree)
        source=fitted(glass,opaque,True,"sobol")
        for ordinal in (0,7):
            counts=launch(args.executable,source,ordinal,geometry,tree,layout,**optics)
            print(json.dumps({"reverse":reverse,"ordinal":ordinal,"counts":dict(counts)}),flush=True)
        for corrupt in ("stale","wrong-pixel","zero-travel"):
            if launch(args.executable,source,0,geometry,tree,layout,corrupt=corrupt,**optics):
                raise ValueError("corrupt witness cannot produce a qualified output")
            print(f"{corrupt} final answer rejected atomically",flush=True)
