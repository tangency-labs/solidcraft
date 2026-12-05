"""Exterior-ray entry and first support reply for the native trace fixture."""
import math
import struct

import numpy as np

from boundary import Ray
from owned_glass_exit import _owned_start, certify_owned_absorption
from run_deferred_glass_wavefront import PATH_BYTES, encode_owned_exit, path_ray, split_paths
from run_deferred_wavefront import fixture
from transport_history import Step

IOR = struct.unpack("<f",struct.pack("<f",1.52))[0]
EXTERIOR_SEEDS = (31,70)  # fixed camera-control draws choose transmission


def pack_exterior_ray(ray, seed):
    direction=np.asarray(ray.direction,dtype=np.float64)
    direction=direction/np.linalg.norm(direction)
    words=bytearray(PATH_BYTES)
    struct.pack_into("<4f",words,0,*ray.origin,0)
    struct.pack_into("<4f",words,16,*direction,0)
    struct.pack_into("<4f",words,32,1,1,1,1)
    struct.pack_into("<4I",words,144,seed,0xffffffff,0,0)
    return bytes(words)


def exterior_request(geometry,tree,rays):
    if len(rays)!=2:
        raise ValueError("the bounded fixture requires two exterior rays")
    camera,_,_,_=fixture(-1.,False,True)
    control=bytearray(368)
    struct.pack_into("<4I",control,0,1801,2,0,0)
    paths=b"".join(pack_exterior_ray(r,EXTERIOR_SEEDS[i]) for i,r in enumerate(rays))
    return (camera+struct.pack("<2I",len(geometry)//144,len(tree)//32)+geometry+tree
            +struct.pack("<2I",2,0)+control+paths)


def first_support_reply(layout,rays,entries,inside,pending):
    supports,answers=[],bytearray()
    for i,(requested,native_hit,native_inside) in enumerate(zip(rays,split_paths(entries),split_paths(inside),strict=True)):
        initial=path_ray(pack_exterior_ray(requested,EXTERIOR_SEEDS[i]))
        observed=path_ray(native_inside)
        entry=layout.first_event(initial).event
        if entry is None or entry.kind!="glass-entry" or len(entry.hits)!=1:
            raise ValueError("fixture does not enter the declared glass first")
        face=entry.hits[0]
        if (struct.unpack_from("<I",native_hit,148)[0]!=face.triangle.primitive
                or struct.unpack_from("<f",native_inside,172)[0]!=1.):
            raise ValueError("native exterior trace or sampled entry disagrees")
        expected_rng=(EXTERIOR_SEEDS[i]*747796405+2891336453)&0xffffffff
        if struct.unpack_from("<4I",native_inside,144)!=(expected_rng,face.triangle.primitive,0,0):
            raise ValueError("glass entry changed the native owner, RNG or error state")
        if abs(struct.unpack_from("<f",native_hit,76)[0]-float(face.t))>2e-5:
            raise ValueError("camera hit distance does not match the exact first event")
        if max(abs(w-1/IOR**2) for w in struct.unpack_from("<3f",native_inside,32))>2e-6:
            raise ValueError("glass entry throughput does not match the declared transmission")
        if max(abs(x-y) for x,y in zip(entry.point,observed.origin,strict=True))>5e-5:
            raise ValueError("native entry anchor differs from exact geometry")
        n=np.asarray(face.normal,dtype=np.float64)
        n/=np.linalg.norm(n)
        d=np.asarray(initial.direction,dtype=np.float64)
        ci=-np.dot(d,n)
        expected=(d+ci*n)/IOR-math.sqrt(1-(1-ci*ci)/IOR**2)*n
        got=np.asarray(observed.direction,dtype=np.float64)
        if np.max(np.abs(expected-got))>2e-6 or np.dot(got,n)>=0:
            raise ValueError("observed direction does not match independent inward Snell proof")
        step=(Step((face.triangle.primitive,),"transmit",observed.direction),)
        carry,_=_owned_start(layout,initial,step,observed,1,8192)
        visibility=layout.finite_visibility(carry.ray,end=2**20,continuation=carry)
        if visibility.state!="opaque-blocked" or len(visibility.blocker)!=1:
            raise ValueError("native entry did not produce the supported opaque-first event")
        hit=visibility.blocker[0]
        proof=certify_owned_absorption(layout,initial,step,observed,1,hit.triangle.primitive)
        state,epoch,sample,pixel,slot,owner,_,reason=struct.unpack_from("<8I",pending,16+32*i)
        if ((state,epoch,sample,pixel,slot,owner)!=(1,1802,9,26+i,face.triangle.primitive,0x3f800000)
                or reason not in (1,2,3,4)):
            raise ValueError("live support request changed the ticket or occupied medium")
        a=bytearray(encode_owned_exit(proof.intersection,epoch=epoch,sample=sample,pixel=pixel,
                                     source_slot=slot,hit_slot=hit.triangle.primitive))
        struct.pack_into("<I",a,28,3)
        struct.pack_into("<f",a,92,proof.physical_distance_mm)
        answers.extend(a)
        supports.append((proof,observed.direction))
    return supports,answers
