"""Execute a certified mixed exit/support batch for actual camera paths."""
import argparse
import cmath
import hashlib
import secrets
from collections import Counter
import json
import math
from pathlib import Path
import struct

import numpy as np

from certified_bvh import CertifiedBvh
from contact_conductor_reference import TEST_REFERENCE, TI_REFERENCE, contact_planes
from optical_medium_distance import distance_words
from owned_glass_exit import (_owned_start,certify_owned_absorption,certify_owned_exit,
                              certify_reflected_exit,certify_after_internal_reflection,OwnedAbsorption)
from probe_process import probe_process
from run_deferred_glass_wavefront import PATH_BYTES,encode_owned_exit,path_ray,read_exact
from run_native_camera_grid import fitted,request,verify,verify_bounce
from run_native_inside_hop import exact_plane_ids
from run_retained_absorber import SIGMA,read_mesh,reference_mirror,snapshot
from transport_history import Step

CAP=128
EPOCH=719
CHAIN_STEPS=9


def capture_words(camera,geometry,tree):
    """Independent host side; the native probe recomputes from its upload."""
    launch=camera[7984:8000]
    if len(launch)!=16 or launch==bytes(16):
        raise ValueError("contact submission needs a distinct launch identity")
    h=hashlib.sha256(b"Penumbra/optical-contact-capture/v1\0"+launch)
    for payload in (camera,geometry,tree,b""):
        h.update(struct.pack("<Q",len(payload)))
        h.update(payload)
    return struct.unpack("<2I",h.digest()[:8])


def tag_answer(raw, tags):
    # The two scalar words occupy existing vec3 padding slots.
    struct.pack_into("<I",raw,76,tags[0])
    struct.pack_into("<I",raw,124,tags[1])


def exact_answers(samples,layout,base,paths,parked,tags,rough_support=False):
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
        stop=None
        if visit.state=="opaque-blocked" and len(visit.blocker)==1:
            stop=certify_owned_absorption(layout,incoming,step,prior,1,visit.blocker[0].triangle.primitive)
            proof,mm,mode=stop.intersection,stop.physical_distance_mm,6 if rough_support else 3
        else:
            proof=certify_owned_exit(layout,incoming,step,prior,1)
            t=visit.event.hits[0].t
            _,_,bits=distance_words(carry.ray,t,t)
            mm,mode=struct.unpack("<f",struct.pack("<I",bits))[0],5
        raw=bytearray(encode_owned_exit(proof,epoch=epoch,sample=ordinal,pixel=pixel,
                                           source_slot=source,hit_slot=proof.primitive))
        struct.pack_into("<I",raw,28,mode)
        struct.pack_into("<f",raw,92,mm)
        tag_answer(raw,tags)
        answers[128*i:128*(i+1)]=raw
        expected[i]=(proof,mm,mode,stop)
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


def controlled_rough_draw(incoming, normal, state, ior, alpha,
                          n_values=(.24,.42,.71), k_values=(3.2,2.4,1.8)):
    """Independent f64 directional replay and Smith/complex-amplitude weight."""
    view = -np.asarray(incoming)
    normal = np.asarray(normal) / np.linalg.norm(normal)
    axis = (0.,0.,1.) if abs(normal[2]) < .8 else (0.,1.,0.)
    tangent = np.cross(axis,normal)
    tangent /= np.linalg.norm(tangent)
    bitangent = np.cross(normal,tangent)
    basis = np.array([tangent,bitangent,normal])
    stretched = (basis @ view) * (alpha,alpha,1.)
    stretched /= np.linalg.norm(stretched)
    uv=[]
    for _ in range(2):
        state=(state*747796405+2891336453)&0xffffffff
        word=(((state>>((state>>28)+4))^state)*277803737)&0xffffffff
        uv.append(((word^(word>>22))>>8)/2**24)
    z = 1. - uv[0] * (1. + stretched[2])
    r = math.sqrt(max(0.,1.-z*z))
    phi = math.tau * uv[1]
    h_local = (stretched + (r*math.cos(phi),r*math.sin(phi),z)) * (alpha,alpha,1.)
    h_local[2] = max(0.,h_local[2])
    half = basis.T @ (h_local / np.linalg.norm(h_local)) if np.linalg.norm(h_local)>1e-10 else normal
    vh = float(view @ half)
    direction = 2.*vh*half-view
    cosine = float(normal @ direction)
    if vh <= 0. or cosine <= 0.:
        return state,None,(0.,0.,0.)
    vh = min(1.,vh)
    g1 = 2./(1.+math.sqrt(1.+alpha**2*(1./min(1.,cosine)**2-1.)))
    energy=[]
    for n,k in zip(n_values,k_values,strict=True):
        m = complex(n,k)/ior
        ct = cmath.sqrt(1.-(1.-vh*vh)/(m*m))
        rs = (vh-m*ct)/(vh+m*ct)
        rp = (m*vh-ct)/(m*vh+ct)
        energy.append(g1*(abs(rs)**2+abs(rp)**2)*.5)
    return state,direction,energy


def verify_second(samples,paths,geometry,expected,final,ids, *, ior=1.52, sigma=SIGMA,
                  material=None):
    live=[]
    counts=Counter()
    for i,sample in enumerate(samples):
        _,before,_=paths[sample.film_index]
        after=final[i*PATH_BYTES:(i+1)*PATH_BYTES]
        if i not in expected:
            if after!=before: raise ValueError("second shade touched an exterior path")
            continue
        proof,mm,mode,_=expected[i]
        ray=path_ray(before)
        state=struct.unpack_from("<I",before,144)[0]
        if mode==6:
            t=struct.unpack_from("<36f",geometry,144*proof.primitive)
            a,b,c=(np.array(t[j:j+3]) for j in (0,4,8))
            if material is None or t[7] != material[3]:
                raise ValueError("proof names a different rough material")
            state,d,gain=controlled_rough_draw(ray.direction,np.cross(b-a,c-a),state,ior,t[7],
                                                material[:3],material[4:7])
            owner=1.
            counts["controlled-rough-null" if d is None else "controlled-rough-support-reflection"]+=1
        elif mode==3:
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
        if d is not None:
            live.append(i)
            if max(abs(x-y) for x,y in zip(struct.unpack_from("<3f",after,16),d,strict=True))>3e-6:
                raise ValueError("second shade direction disagrees with independent optics")
        extinction=struct.unpack("<3f",struct.pack("<3f",*sigma))
        want=[v*g*math.exp(-s*mm) for v,g,s in zip(struct.unpack_from("<3f",before,32),gain,extinction,strict=True)]
        if max(abs(x-y) for x,y in zip(struct.unpack_from("<3f",after,32),want,strict=True))>3e-6:
            raise ValueError("second shade used the wrong physical extinction or surface energy")
    if sorted(ids)!=live:
        raise ValueError("second shade enqueued a null event, duplicated or lost a continuation")
    return counts


def check_rough_return(samples,layout,geometry,expected,final,ids,p,bank,ior,sigma,tags,
                       corrupt=None,*,follow_chain=False,material=None):
    parked=read_exact(p.stdout,bank)
    answers=bytearray(CAP*128)
    need_return = set(ids) & {i for i,(_,_,mode,_) in expected.items() if mode==6}
    return_proofs={}
    exact_sources={}
    paths={}
    for i,sample in enumerate(samples):
        after=final[i*PATH_BYTES:(i+1)*PATH_BYTES]
        paths[sample.film_index]=("after-second-shade",after,i in ids)
        state,epoch,ordinal,pixel,source,owner,_,why=struct.unpack_from("<8I",parked,16+32*i)
        if i not in need_return:
            if state: raise ValueError("unrelated continuation entered the rough-return queue")
            continue
        stop=expected[i][3]
        if (state,epoch,ordinal,pixel,source,owner,why)!=(
                1,EPOCH+1,sample.ordinal,sample.film_index,stop.intersection.primitive,0x3f800000,8):
            raise ValueError("rough return did not carry its exact support ownership")
        proof,mm,previous=certify_reflected_exit(layout,stop,path_ray(after),retain_event=True)
        exact_sources[i]=previous
        raw=bytearray(encode_owned_exit(proof,epoch=epoch,sample=ordinal,pixel=pixel,
                                       source_slot=source,hit_slot=proof.primitive))
        struct.pack_into("<I",raw,28,4)
        struct.pack_into("<f",raw,92,mm)
        tag_answer(raw,tags)
        answers[128*i:128*(i+1)]=raw
        return_proofs[i]=(proof,mm,4,None)
    bad_third=corrupt in ("stale-rough-return","wrong-return-capture")
    if bad_third:
        if len(return_proofs) < 2:
            raise ValueError("rough-return reject control needs two live support legs")
        # Only the last row is wrong. Earlier valid proofs must not commit.
        late=128*max(return_proofs)
        if corrupt=="stale-rough-return":
            struct.pack_into("<I",answers,late,EPOCH)
        elif corrupt=="wrong-return-capture":
            struct.pack_into("<I",answers,late+124,tags[1]^1)
        else:
            raise ValueError("unrecognized rough-return control")
    p.stdin.write(answers)
    p.stdin.flush()
    claimed=read_exact(p.stdout,bank)
    installed=read_exact(p.stdout,len(samples)*PATH_BYTES)
    if bad_third:
        if claimed!=parked or installed!=final:
            raise ValueError("stale rough-return reply partially modified the batch")
        return {f"{corrupt}-rejected":1}
    if any(struct.unpack_from("<I",claimed,16+32*i)[0]!=2 for i in need_return):
        raise ValueError("rough-return proof was not accepted")
    after=read_exact(p.stdout,len(samples)*PATH_BYTES)
    count=struct.unpack("<I",read_exact(p.stdout,4))[0]
    outgoing=struct.unpack(f"<{count}I",read_exact(p.stdout,4*count))
    counts=verify_second(samples,paths,geometry,return_proofs,after,outgoing,ior=ior,sigma=sigma)
    report=Counter({f"rough-return-{key}":value for key,value in counts.items()})
    if follow_chain:
        report.update(check_internal_return(samples,layout,geometry,exact_sources,after,outgoing,p,
                      bank,ior,sigma,tags,material,corrupt=corrupt=="stale-after-reflection"))
    return report


def check_internal_return(samples,layout,geometry,exact_sources,previous,ids,p,bank,ior,sigma,tags,
                          material,*,corrupt=False):
    """Continue an exact path after a stochastic reflection, up to 12 events."""
    report=Counter()
    for epoch_expected in range(EPOCH+2,EPOCH+2+CHAIN_STEPS):
        parked=read_exact(p.stdout,bank)
        answers=bytearray(CAP*128)
        expected={}
        next_sources={}
        paths={}
        live=set(ids)
        if not live <= exact_sources.keys():
            raise ValueError("the return queue changed source ownership")
        for i,sample in enumerate(samples):
            before=previous[i*PATH_BYTES:(i+1)*PATH_BYTES]
            paths[sample.film_index]=("after-return",before,i in live)
            state,epoch,ordinal,pixel,source,owner,_,why=struct.unpack_from("<8I",parked,16+32*i)
            if i not in live or struct.unpack_from("<f",before,172)[0]==0.:
                if state: raise ValueError("an unrelated or exterior ray entered the deep queue")
                continue
            witness=exact_sources[i]
            from_support=isinstance(witness,OwnedAbsorption)
            primitive=witness.intersection.primitive if from_support else witness.event.hits[0].triangle.primitive
            if (state,epoch,ordinal,pixel,source,owner,why)!=(
                    1,epoch_expected,sample.ordinal,sample.film_index,primitive,
                    0x3f800000,8 if from_support else 2):
                raise ValueError("invalid scope of a repeated contact ticket")
            if from_support:
                proof,mm,next_witness=certify_reflected_exit(layout,witness,path_ray(before),retain_event=True)
                mode=4
            else:
                proof,mm,mode,next_witness=certify_after_internal_reflection(layout,witness,path_ray(before),1,2)
            raw=bytearray(encode_owned_exit(proof,epoch=epoch,sample=ordinal,pixel=pixel,
                                           source_slot=source,hit_slot=proof.primitive))
            struct.pack_into("<I",raw,28,mode)
            struct.pack_into("<f",raw,92,mm)
            tag_answer(raw,tags)
            answers[128*i:128*(i+1)]=raw
            expected[i]=(proof,mm,mode,None)
            next_sources[i]=next_witness
        if not expected and not corrupt:
            return report
        if corrupt:
            if len(expected)<2:
                raise ValueError("late deep-leg rejection needs two independently certified paths")
            struct.pack_into("<I",answers,128*max(expected),epoch_expected-1)
        p.stdin.write(answers)
        p.stdin.flush()
        claimed=read_exact(p.stdout,bank)
        installed=read_exact(p.stdout,len(samples)*PATH_BYTES)
        if corrupt:
            if claimed!=parked or installed!=previous:
                raise ValueError("a stale deep-leg reply partially changed the batch")
            return {"stale-after-reflection-rejected":1}
        if any(struct.unpack_from("<I",claimed,16+32*i)[0]!=2 for i in expected):
            raise ValueError("repeated exact optical event was not accepted")
        previous=read_exact(p.stdout,len(samples)*PATH_BYTES)
        count=struct.unpack("<I",read_exact(p.stdout,4))[0]
        ids=struct.unpack(f"<{count}I",read_exact(p.stdout,4*count))
        counts=verify_second(samples,paths,geometry,expected,previous,ids,ior=ior,sigma=sigma,
                             material=material)
        report.update({f"event-{epoch_expected-EPOCH+2}-{key}":value for key,value in counts.items()})
        exact_sources=next_sources
    retained=sum(struct.unpack_from("<f",previous,i*PATH_BYTES+172)[0]!=0. for i in ids)
    if retained:
        report["diagnostic-depth-exhausted-still-in-glass"]=retained
    return report

def launch(exe,source,ordinal,geometry,tree,layout,corrupt=None, *, ior=1.52, sigma=SIGMA, rough_support=False, follow_return=False, follow_chain=False, packed_material=None):
    corrupt_return = corrupt in ("stale-rough-return","wrong-return-capture","stale-after-reflection")
    wrong_finish = corrupt=="wrong-finish"
    wrong_support = corrupt=="wrong-support"
    stale_capture = corrupt=="stale-capture"
    samples,body=request(source,(0,0,12,10),ordinal,geometry,tree)
    material=None
    if rough_support:
        if packed_material is None or len(packed_material)!=32:
            raise ValueError("rough contact needs a full explicit material packet")
        material=struct.unpack("<8f",packed_material)
        # Camera.optical[0].planes[2..4], same packet as RoughBondConductor.
        # This is fixed input for a diagnostic with no analytic optical box.
        body=body[:240]+packed_material+body[272:]
        if wrong_finish:
            only_test=bytearray(body)
            struct.pack_into("<f",only_test,252,material[3]*.5)
            body=bytes(only_test)
    camera=bytearray(body[:8016])
    struct.pack_into("<2f",camera,7968,1.,3. if wrong_support else 2.)
    camera[7984:8000]=secrets.token_bytes(16)
    tags=capture_words(camera,geometry,tree)
    body=bytes(camera)+body[8016:]
    if follow_chain:
        body=body[:-4]+struct.pack("<I",CHAIN_STEPS)
    n=len(samples)
    base_len=2*n*PATH_BYTES+4*(1+n)
    bank=16+32*CAP
    mode="--camera-owned-chain" if follow_chain else "--camera-owned-return" if follow_return else "--camera-owned"
    with probe_process([exe,mode]) as p:
        p.stdin.write(body)
        p.stdin.flush()
        _,_,base,kinds=verify(samples,layout,read_exact(p.stdout,base_len))
        shaded=read_exact(p.stdout,n*PATH_BYTES)
        count=read_exact(p.stdout,4)
        queue=read_exact(p.stdout,4*struct.unpack("<I",count)[0])
        _,paths=verify_bounce(samples,layout,base,kinds,shaded+count+queue,ior=ior,sigma=sigma)
        parked=read_exact(p.stdout,bank)
        answers,expected=exact_answers(samples,layout,base,paths,parked,tags,rough_support)
        if corrupt is not None and not (corrupt_return or wrong_finish or wrong_support):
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
            elif stale_capture or corrupt in ("stale-material","stale-geometry"):
                # The identities, epoch and candidate coordinates are
                # otherwise unchanged. A late reply from another immutable
                # byte capture must not authorize this one.
                other=bytearray(camera)
                staged_geometry=geometry
                if stale_capture:
                    other[7984]^=1
                elif corrupt=="stale-material":
                    other[240]^=1
                else:
                    alt=bytearray(geometry)
                    alt[0]^=1
                    staged_geometry=alt
                words=capture_words(other,staged_geometry,tree)
                struct.pack_into("<I",answers,pos+76,words[0])
                struct.pack_into("<I",answers,pos+124,words[1])
            else:
                raise ValueError("unknown corrupt reply control")
        if (wrong_finish or wrong_support) and not any(mode==6 for _,_,mode,_ in expected.values()):
            raise ValueError("material refusal control needs an actual support hit")
        p.stdin.write(answers)
        p.stdin.flush()
        claimed=read_exact(p.stdout,bank)
        installed=read_exact(p.stdout,n*PATH_BYTES)
        if corrupt is not None and not corrupt_return:
            if claimed!=parked or installed!=shaded or p.communicate(timeout=10)[0] or p.returncode:
                raise ValueError(f"{corrupt} reply partially committed the batch")
            return Counter()
        if any(struct.unpack_from("<I",claimed,16+32*i)[0]!=2 for i in expected):
            raise ValueError("an independently owned batch was not accepted")
        final=read_exact(p.stdout,n*PATH_BYTES)
        count=struct.unpack("<I",read_exact(p.stdout,4))[0]
        ids=struct.unpack(f"<{count}I",read_exact(p.stdout,4*count))
        counts=verify_second(samples,paths,geometry,expected,final,ids,ior=ior,sigma=sigma,material=material)
        if follow_return:
            counts.update(check_rough_return(samples,layout,geometry,expected,final,ids,p,bank,ior,sigma,tags,
                          corrupt if corrupt_return else None,follow_chain=follow_chain,
                          material=material))
        if p.communicate(timeout=10)[0] or p.returncode:
            raise ValueError("unexpected mixed ownership output")
        return counts


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("executable",type=Path)
    p.add_argument("glass",type=Path)
    p.add_argument("support",type=Path)
    p.add_argument("--glass-ior",type=float,default=1.52)
    p.add_argument("--glass-extinction",type=float,nargs=3,default=SIGMA)
    p.add_argument("--support-roughness",type=float,help="perceptual roughness from the separately checked finish")
    p.add_argument("--support-model",choices=(TEST_REFERENCE,TI_REFERENCE),default=TEST_REFERENCE)
    p.add_argument("--follow-rough-return",action="store_true")
    p.add_argument("--follow-chain",action="store_true",
                   help="check up to twelve exact optical events from the camera")
    p.add_argument("--ordinals",type=int,nargs="+",default=[0,7])
    args=p.parse_args()
    args.follow_rough_return |= args.follow_chain
    if args.support_roughness is not None and not 0.1 <= args.support_roughness <= 1.:
        p.error("support roughness must be within [0.1,1]")
    if any(not 0<=value<2**32 for value in args.ordinals) or len(args.ordinals)>32:
        p.error("invalid or unbounded sample ordinals")
    if args.follow_rough_return and args.support_roughness is None:
        p.error("rough return requires an explicit support roughness")
    material=contact_planes(args.support_model,args.support_roughness) if args.support_roughness is not None else None
    optics=dict(ior=args.glass_ior,sigma=args.glass_extinction,packed_material=material)
    glass,opaque=read_mesh(args.glass),read_mesh(args.support)
    for reverse in (False,True):
        geometry,tree=snapshot(glass,opaque,reverse,ior=args.glass_ior,sigma=args.glass_extinction)
        if args.support_roughness is not None:
            g=bytearray(geometry)
            for pos in range(0,len(g),144):
                if struct.unpack_from("<f",g,pos+12)[0]==2.:
                    struct.pack_into("<f",g,pos+28,args.support_roughness**2)
            geometry=bytes(g)
        geometry=exact_plane_ids(geometry)
        layout=CertifiedBvh(geometry,tree)
        source=fitted(glass,opaque,True,"sobol")
        for ordinal in args.ordinals:
            counts=launch(args.executable,source,ordinal,geometry,tree,layout,**optics,rough_support=args.support_roughness is not None,follow_return=args.follow_rough_return,follow_chain=args.follow_chain)
            report={"reverse":reverse,"ordinal":ordinal,"counts":dict(counts)}
            if material is not None:
                report["controlled_support_model"]=args.support_model
            print(json.dumps(report),flush=True)
        for corrupt in ("stale","wrong-pixel","zero-travel","stale-capture","stale-material","stale-geometry"):
            if launch(args.executable,source,0,geometry,tree,layout,corrupt=corrupt,**optics,rough_support=args.support_roughness is not None):
                raise ValueError("corrupt witness cannot produce a qualified output")
            print(f"{corrupt} final answer rejected atomically",flush=True)
        if material is not None:
            for corrupt in ("wrong-finish","wrong-support"):
                rejected=launch(args.executable,source,7,geometry,tree,layout,
                                corrupt=corrupt,rough_support=True,**optics)
                if rejected:
                    raise ValueError("a mismatched support reply cannot shade")
                print(f"{corrupt} rejected atomically",flush=True)
        if args.follow_rough_return:
            for corrupt in ("stale-rough-return","wrong-return-capture"):
                rejected=launch(args.executable,source,7,geometry,tree,layout,
                                corrupt=corrupt,rough_support=True,follow_return=True,**optics)
                if rejected.get(f"{corrupt}-rejected")!=1:
                    raise ValueError("third event did not fail atomically")
                print(f"{corrupt} final answer rejected atomically",flush=True)
        if args.follow_chain:
            rejected=launch(args.executable,source,7,geometry,tree,layout,
                            corrupt="stale-after-reflection",rough_support=True,follow_return=True,
                            follow_chain=True,**optics)
            if rejected.get("stale-after-reflection-rejected")!=1:
                raise ValueError("fourth event did not fail atomically")
            print("stale-after-reflection final answer rejected atomically",flush=True)
