"""Private retained-pair replay through native resume and shade, not ordinary admission.

The caller supplies the extracted pair and previously observed camera and
refracted directions. Bounds/first hit and optical ownership are recomputed
over all packed geometry. Treat the opaque support only as a declared black or mirror
diagnostic fixture; the mirror uses explicit reference constants, not the authored BRDF or an image crop.
"""
import cmath
import math
from pathlib import Path
import struct
import subprocess
import sys

import numpy as np

from boundary import Ray, Unresolved
from certified_bvh import CertifiedBvh
from owned_glass_exit import _owned_start, certify_owned_absorption, certify_reflected_exit
from run_deferred_glass_wavefront import PATH_BYTES, encode_owned_exit
from run_deferred_wavefront import fixture
from transport_history import Step

SIGMA = (.012,.009,.006)


def read_mesh(path):
    if not 44 <= path.stat().st_size <= 8+8192*36:
        raise ValueError("private fixture mesh exceeds the test lane")
    raw=path.read_bytes()
    if raw[:8]!=b"PENCERT1" or (len(raw)-8)%36:
        raise ValueError("invalid fixture mesh layout")
    vertices=np.frombuffer(raw[8:],"<f4").reshape(-1,3,3)
    if not np.isfinite(vertices).all():
        raise ValueError("nonfinite fixture vertex")
    return vertices


def snapshot(glass, opaque, reverse, *, ior=1.52, sigma=SIGMA):
    if (not math.isfinite(ior) or not 1. <= ior <= 10. or len(sigma)!=3
            or not all(math.isfinite(x) and 0.<=x<=1e6 for x in sigma)):
        raise ValueError("invalid bounded dielectric probe optics")
    points=np.concatenate((glass,opaque))
    if not 2 <= len(points)<=8192:
        raise ValueError("combined retained facet limit")
    owners=np.array([1]*len(glass)+[2]*len(opaque))
    triangles,nodes=[],[None]
    center=points.mean(axis=1,dtype=np.float64)
    def build(group,at):
        tsp=points[group]
        lo=tsp.min(axis=(0,1))
        hi=tsp.max(axis=(0,1))
        if len(group)<=4:
            start,count=len(triangles),len(group)
            triangles.extend(group)
        else:
            start,count=len(nodes),0
            nodes.extend([None,None])
            axis=int(np.argmax(hi-lo))
            group=group[np.argsort(center[group,axis],kind="stable")]
            if reverse:
                group=group[::-1]
            middle=len(group)//2
            build(group[:middle],start)
            build(group[middle:],start+1)
        nodes[at]=struct.pack("<3fI3fI",*lo,start,*hi,count)
    build(np.arange(len(points)),0)
    geometry=bytearray()
    for i in triangles:
        owner=int(owners[i])
        a,b,c=points[i]
        glass=owner==1
        geometry.extend(struct.pack("<36f",*a,owner,*b,0,*c,0,
                                    glass,glass,glass,0,glass,0,0,0,*([0]*12),
                                    *(sigma if glass else (0,0,0)),ior if glass else 0))
    return bytes(geometry),b"".join(nodes)


def rays(path):
    if path.stat().st_size>1<<20:
        raise ValueError("retained observations exceed the fixture bound")
    sources={}
    for line in path.read_text().splitlines():
        p=list(map(float,line.split()))
        if len(p)!=14 or not all(math.isfinite(v) for v in p):
            raise ValueError("invalid retained observation")
        if p[1]==0:
            sources[int(p[0])]=Ray(p[2:5],p[5:8])
        elif p[-1]==5:
            yield sources[int(p[0])],p[5:8]


def prove(layout, records, *, exit_geometry=None, with_incident=False):
    proved=[]
    for incoming,direction in records:
        try:
            event=layout.first_event(incoming).event
            if event is None or event.kind!="glass-entry" or len(event.hits)!=1:
                continue
            prefix=[Step((event.hits[0].triangle.primitive,),"transmit",direction)]
            observed=Ray(event.point,direction)
            carry,_=_owned_start(layout,incoming,prefix,observed,1,8192)
            result=layout.finite_visibility(carry.ray,end=2**20,continuation=carry)
            if result.state!="opaque-blocked" or len(result.blocker)!=1:
                continue
            q=certify_owned_absorption(layout,incoming,prefix,observed,1,result.blocker[0].triangle.primitive)
            if exit_geometry is not None:
                predicted,_=reference_mirror(direction,exit_geometry,q.intersection.primitive)
                predicted=tuple(float(x) for x in np.asarray(predicted,dtype=np.float32))
                carry=Ray.from_words(q.intersection.endpoint.hi,q.intersection.endpoint.lo,predicted)
                certify_reflected_exit(layout,q,carry)
            proved.append((q,direction,incoming) if with_incident else (q,direction))
        except Unresolved:
            continue
        if len(proved)==2:
            return proved
    raise Unresolved("fewer than two authenticated interior support rays")


def reference_mirror(direction, geometry, primitive, ior=1.52):
    row=struct.unpack_from("<36f",geometry,144*primitive)
    a,b,c=(np.array(row[i:i+3]) for i in (0,4,8))
    n=np.cross(b-a,c-a)
    n=n/np.linalg.norm(n)
    cosine=float(np.clip(-np.dot(direction,n),0,1))
    output=np.asarray(direction)-2*np.dot(n,direction)*n
    result=[]
    incident_ior=struct.unpack("<f",struct.pack("<f",ior))[0]
    for real,imag in zip((.24,.42,.71),(3.2,2.4,1.8),strict=True):
        m=complex(real,imag)/incident_ior
        gamma=cmath.sqrt(m*m-(1-cosine*cosine))
        rs=(cosine-gamma)/(cosine+gamma)
        rp=(m*m*cosine-gamma)/(m*m*cosine+gamma)
        result.append((abs(rs)**2+abs(rp)**2)/2)
    return output,result


def make_request(geometry, tree, proof, *, corrupt=False, reflector=False):
    camera,_,_,_=fixture(-1.,False,True)
    control=bytearray(368)
    struct.pack_into("<4I",control,0,1802,2,0,0)
    paths=bytearray(2*PATH_BYTES)
    for i,(q,direction) in enumerate(proof):
        event=q.intersection
        a=i*PATH_BYTES
        struct.pack_into("<4f",paths,a,*event.origin.hi,1)
        struct.pack_into("<4f",paths,a+16,*direction,0)
        struct.pack_into("<4f",paths,a+32,1,1,1,1)
        struct.pack_into("<4f",paths,a+48,0,0,0,1)
        struct.pack_into("<4f",paths,a+128,*event.origin.lo,0)
        struct.pack_into("<4I",paths,a+144,123+i,event.source,0,0)
        struct.pack_into("<4f",paths,a+160,*SIGMA,1)
        struct.pack_into("<8I",control,16+32*i,1,1802,9,26+i,event.source,0x3f800000,
                         event.primitive,2)
        answer=bytearray(encode_owned_exit(event,epoch=1802,sample=9,pixel=26+i,
                                           source_slot=event.source,hit_slot=event.primitive))
        struct.pack_into("<I",answer,28,3 if reflector else 2)
        struct.pack_into("<f",answer,92,q.physical_distance_mm)
        control[80+128*i:208+128*i]=answer
        struct.pack_into("<3f",control,336+16*i,*event.origin.radius)
    if corrupt:
        struct.pack_into("<I",control,208+20,0xffffffff)
    request=(camera+struct.pack("<2I",len(geometry)//144,len(tree)//32)+geometry+tree
             +struct.pack("<2I",2,0)+control+paths)
    return request,control,paths


def run(exe, geometry, tree, proof, *, corrupt=False, reflector=False):
    request,control,paths=make_request(geometry,tree,proof,corrupt=corrupt,reflector=reflector)
    result=subprocess.run([exe,"--retained-absorb-shade"],input=request,stdout=subprocess.PIPE,
                          timeout=40,check=True).stdout
    if corrupt:
        assert len(result)==80+2*PATH_BYTES
        assert result[:80]==control[:80] and result[80:]==paths
        return None
    assert len(result)==80+4*PATH_BYTES+32+4+32
    expected_queue=2 if reflector else 0
    assert struct.unpack_from("<I",result,len(result)-36)[0]==expected_queue
    assert struct.unpack("<8f",result[-32:])==(0.,0.,0.,1.)*2
    assert [struct.unpack_from("<I",result,off)[0] for off in (16,48)]==[2,2]
    error=0.
    for i,(q,direction) in enumerate(proof):
        offset=80+(2+i)*PATH_BYTES
        values=struct.unpack_from("<3f",result,offset+32)
        want=[math.exp(-v*q.physical_distance_mm) for v in SIGMA]
        if reflector:
            direction_expected,rgb=reference_mirror(direction,geometry,q.intersection.primitive)
            assert max(abs(x-y) for x,y in zip(struct.unpack_from("<3f",result,offset+16),direction_expected,strict=True))<2e-6
            assert struct.unpack_from("<3f",result,offset)==q.intersection.endpoint.hi
            assert struct.unpack_from("<3f",result,offset+128)==q.intersection.endpoint.lo
            assert struct.unpack_from("<3f",result,80+4*PATH_BYTES+16*i)==q.intersection.endpoint.radius
            want=[x*y for x,y in zip(want,rgb,strict=True)]
        error=max(error,max(abs(a-b) for a,b in zip(values,want,strict=True)))
        assert struct.unpack_from("<4I",result,offset+144)==(123+i,q.intersection.primitive,0,0)
        assert struct.unpack_from("<f",result,offset+172)[0]==1
    assert error<1e-6
    return error


if __name__=="__main__":
    executable,glass,opaque,observations=map(Path,sys.argv[1:])
    records=list(rays(observations))
    for reverse in (False,True):
        geometry,tree=snapshot(read_mesh(glass),read_mesh(opaque),reverse)
        proof=prove(CertifiedBvh(geometry,tree),records)
        e=run(executable,geometry,tree,proof)
        assert run(executable,geometry,tree,proof,corrupt=True) is None
        mirror=run(executable,geometry,tree,proof,reflector=True)
        assert run(executable,geometry,tree,proof,reflector=True,corrupt=True) is None
        print("two retained support paths, pack_reverse",reverse,"max_RGB_error",e,
              "controlled mirror",mirror,"; corrupt second reply refused atomically")
