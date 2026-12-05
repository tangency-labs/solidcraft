"""Submit the next actual trace leg after the certified support mirror.

This checks the reply before any shade/film publication. A real Opus pair
is used with declared test constants and a seeded prior glass bounce.
"""
import math
from pathlib import Path
import struct
import subprocess
import sys

import numpy as np

from certified_bvh import CertifiedBvh
from owned_glass_exit import certify_reflected_exit
from run_deferred_glass_wavefront import PATH_BYTES, encode_owned_exit, path_ray, read_exact, split_paths
from run_retained_absorber import SIGMA, make_request, prove, rays, read_mesh, reference_mirror, snapshot
from run_retained_camera_entry import exterior_request, first_support_reply


def run(exe, geometry, tree, layout, supports, *, corrupt=False, outside=None):
    if outside is None:
        request,_,initial=make_request(geometry,tree,supports,reflector=True)
        mode="--retained-support-return"
    else:
        request=exterior_request(geometry,tree,outside)
        initial=None
        mode="--retained-camera-return"
    with subprocess.Popen([exe,mode],stdin=subprocess.PIPE,stdout=subprocess.PIPE) as p:
        p.stdin.write(request)
        p.stdin.flush()
        if outside is not None:
            native_entry=read_exact(p.stdout,2*PATH_BYTES)
            native_inside=read_exact(p.stdout,2*PATH_BYTES)
            assert struct.unpack("<I",read_exact(p.stdout,4))==(2,)
        native_pending=read_exact(p.stdout,80)
        assert struct.unpack_from("<I",native_pending,8)[0]==0
        parked_inside=read_exact(p.stdout,2*PATH_BYTES)
        if outside is not None:
            assert parked_inside==native_inside, ([struct.unpack_from("<4I4f",r,144) for r in split_paths(native_inside)], [struct.unpack_from("<8I",native_pending,i) for i in (16,48)])
            supports,answers=first_support_reply(layout,outside,native_entry,native_inside,native_pending)
            p.stdin.write(answers)
            p.stdin.flush()
        else:
            assert parked_inside==initial
        for i,(support,_) in enumerate(supports):
            state,epoch,sample,pixel,source,owner_bits,_,reason=struct.unpack_from("<8I",native_pending,16+32*i)
            assert (state,epoch,sample,pixel)==(1,1802,9,26+i)
            assert source==support.intersection.source and owner_bits==0x3f800000
            assert reason in (1,2,3,4)
        first=read_exact(p.stdout,80)
        assert [struct.unpack_from("<I",first,i)[0] for i in (16,48)]==[2,2]
        read_exact(p.stdout,2*PATH_BYTES)  # installed first hit
        reflected=read_exact(p.stdout,2*PATH_BYTES)
        reflected_radii=read_exact(p.stdout,32)
        assert struct.unpack("<I",read_exact(p.stdout,4))==(2,)
        error_at_support=0.
        for i,(before,after,(support,direction)) in enumerate(
                zip(split_paths(parked_inside),split_paths(reflected),supports,strict=True)):
            contact=support.intersection
            out,gain=reference_mirror(direction,geometry,contact.primitive)
            assert max(abs(v-w) for v,w in zip(struct.unpack_from("<3f",after,16),out,strict=True))<2e-6
            expect=[w*f*math.exp(-s*support.physical_distance_mm)
                    for w,f,s in zip(struct.unpack_from("<3f",before,32),gain,SIGMA,strict=True)]
            error_at_support=max(error_at_support,*(abs(v-w) for v,w in
                                 zip(struct.unpack_from("<3f",after,32),expect,strict=True)))
            assert struct.unpack_from("<3f",after,0)==contact.endpoint.hi
            assert struct.unpack_from("<3f",after,128)==contact.endpoint.lo
            assert struct.unpack_from("<3f",reflected_radii,16*i)==contact.endpoint.radius
            assert struct.unpack_from("<I",after,144)==struct.unpack_from("<I",before,144)
            assert struct.unpack_from("<I",after,148)==(contact.primitive,)
            assert struct.unpack_from("<I",after,156)==(0,)
            assert struct.unpack_from("<f",after,172)==(1.,)
        assert error_at_support<3e-6
        parked=read_exact(p.stdout,80)
        still=read_exact(p.stdout,2*PATH_BYTES)
        assert still==reflected, "parking cannot modify the retained path"

        packets,answers=[],bytearray()
        for i,(before,(support,_)) in enumerate(zip(split_paths(reflected),supports,strict=True)):
            state,epoch,sample,pixel,source,owner_bits,_,reason=struct.unpack_from("<8I",parked,16+32*i)
            assert (state,epoch,sample,pixel,reason)==(1,1803,9,26+i,8)
            assert owner_bits==0x3f800000 and source==support.intersection.primitive
            ray=path_ray(before)
            exit_proof,mm=certify_reflected_exit(layout,support,ray)
            assert exit_proof.source==source and exit_proof.primitive!=source
            answer=bytearray(encode_owned_exit(exit_proof,epoch=epoch,sample=sample,pixel=pixel,
                                               source_slot=source,hit_slot=exit_proof.primitive))
            struct.pack_into("<I",answer,28,4)
            struct.pack_into("<f",answer,92,mm)
            answers.extend(answer)
            packets.append((exit_proof,mm,ray))

        if corrupt:
            # Try to reuse the first epoch in the second ray.
            struct.pack_into("<I",answers,128,1802)
        p.stdin.write(answers)
        p.stdin.flush()
        claimed=read_exact(p.stdout,80)
        installed=read_exact(p.stdout,2*PATH_BYTES)
        if corrupt:
            assert claimed==parked and installed==reflected
            assert read_exact(p.stdout,32)==bytes(32)
            assert p.communicate(timeout=40)[0]==b"" and p.returncode==0
            return None

        assert [struct.unpack_from("<I",claimed,i)[0] for i in (16,48)]==[2,2]
        output=read_exact(p.stdout,2*PATH_BYTES)
        carry=read_exact(p.stdout,64)
        assert carry[32:]==bytes(32), "support authorization must be consumed after shade"
        assert struct.unpack("<I",read_exact(p.stdout,4))==(2,)
        assert struct.unpack("<8f",read_exact(p.stdout,32))==(0.,0.,0.,1.)*2
        assert p.communicate(timeout=40)[0]==b"" and p.returncode==0

    max_error=0.
    transmissions=0
    ior=struct.unpack("<f",struct.pack("<f",1.52))[0]
    for i,(prior,after,(proof,mm,ray)) in enumerate(zip(split_paths(reflected),split_paths(output),packets,strict=True)):
        expected=(struct.unpack_from("<I",prior,144)[0]*747796405+2891336453)&0xffffffff
        assert struct.unpack_from("<4I",after,144)==(expected,proof.primitive,0,0)
        assert struct.unpack_from("<3f",after,0)==proof.endpoint.hi
        assert struct.unpack_from("<3f",after,128)==proof.endpoint.lo
        assert struct.unpack_from("<3f",carry,16*i)==proof.endpoint.radius
        owner=struct.unpack_from("<f",after,172)[0]
        assert owner in (0.,1.)
        tri=struct.unpack_from("<36f",geometry,144*proof.primitive)
        a,b,c=(np.array(tri[i:i+3]) for i in (0,4,8))
        normal=np.cross(b-a,c-a)
        normal/=np.linalg.norm(normal)
        incidence=float(np.clip(np.dot(np.array(ray.direction,dtype=float),normal),0,1))
        assert incidence>0
        st2=ior*ior*(1-incidence*incidence)
        word=(((expected>>((expected>>28)+4))^expected)*277803737)&0xffffffff
        draw=(((word>>22)^word)>>8)/16777216.
        if st2>=1:
            assert owner==1.
        else:
            ct=math.sqrt(1-st2)
            rs=(ior*incidence-ct)/(ior*incidence+ct)
            rp=(incidence-ior*ct)/(incidence+ior*ct)
            transmit=draw>=.5*(rs*rs+rp*rp)
            assert owner==(0. if transmit else 1.)
        out_side=float(np.dot(np.asarray(struct.unpack_from("<3f",after,16)),normal))
        assert (out_side>0)==(owner==0.)
        transmissions+=int(owner==0.)
        gain=ior*ior if owner==0. else 1.
        want=[v*math.exp(-s*mm)*gain for v,s in zip(struct.unpack_from("<3f",prior,32),SIGMA,strict=True)]
        error=max(abs(v-u) for v,u in zip(struct.unpack_from("<3f",after,32),want,strict=True))
        max_error=max(max_error,error)
    assert max_error<3e-6
    return transmissions,max(error_at_support,max_error)


if __name__=="__main__":
    args=sys.argv[1:]
    exterior=args[-1]=="--exterior"
    if exterior: args.pop()
    executable,glass,opaque,observations=map(Path,args)
    records=list(rays(observations))
    for reverse in (False,True):
        geometry,tree=snapshot(read_mesh(glass),read_mesh(opaque),reverse)
        layout=CertifiedBvh(geometry,tree)
        good=prove(layout,records,exit_geometry=geometry,with_incident=exterior)
        outside=[q[2] for q in good] if exterior else None
        good=[q[:2] for q in good]
        print("two native reflected return legs, reverse",reverse,"from exterior",exterior,
              run(executable,geometry,tree,layout,good,outside=outside))
        assert run(executable,geometry,tree,layout,good,corrupt=True,outside=outside) is None
        print("stale second return refused atomically")
