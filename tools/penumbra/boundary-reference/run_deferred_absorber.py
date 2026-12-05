"""Synthetic fixture: native intersect pauses, proved interior black hit reaches shade."""
import math
import struct
import subprocess
import sys

from certified_bvh import CertifiedBvh
from owned_glass_exit import certify_owned_absorption
from run_deferred_glass_wavefront import (
    PATH_BYTES, SIGMA_D, encode_owned_exit, path_ray, read_exact, scene, split_paths,
)
from transport_history import Step


def run(executable, *, reverse=False, damage=None):
    depth = .25
    camera, geo, tree = scene(depth, reverse=reverse, blocker=-1.125, black_blocker=True)
    layout = CertifiedBvh(geo, tree)
    (absorber,) = [t for t in range(len(geo)//144)
                   if struct.unpack_from("<3f",geo,t*144+48) == (0.,0.,0.)]
    payload = camera + struct.pack("<2I", len(geo)//144, len(tree)//32) + geo + tree + struct.pack("<2I",2,0)
    with subprocess.Popen([executable,"--glass"],stdin=subprocess.PIPE,stdout=subprocess.PIPE) as p:
        p.stdin.write(payload)
        p.stdin.flush()

        def read_stage():
            state = read_exact(p.stdout,80)
            assert struct.unpack_from("<I",state,8)[0] == 0
            return state,read_exact(p.stdout,2*PATH_BYTES)

        status, previous = read_stage()
        assert all(struct.unpack_from("<I",status,off)[0] == 0 for off in (16,48))
        incoming = [path_ray(row) for row in split_paths(previous)]
        first = [layout.first_event(ray).event for ray in incoming]
        assert all(event.kind == "glass-entry" and len(event.hits)==1 for event in first)

        status, observation = read_stage()
        answers = bytearray()
        proofs = []
        for i,row in enumerate(split_paths(observation)):
            state,epoch,sample,pixel,source,_,_,reason = struct.unpack_from("<8I",status,16+32*i)
            assert (state,epoch,sample,pixel,reason)==(1,9001,9,26+i,2)
            assert source==first[i].hits[0].triangle.primitive
            ray=path_ray(row)
            path = certify_owned_absorption(layout,incoming[i],[Step((source,), "transmit", ray.direction)],
                                           ray,1,absorber)
            proofs.append(path)
            answer=bytearray(encode_owned_exit(path.intersection,epoch=epoch,sample=sample,pixel=pixel,
                                               source_slot=source,hit_slot=absorber))
            struct.pack_into("<I",answer,28,2)
            struct.pack_into("<f",answer,92,path.physical_distance_mm)
            answers.extend(answer)

        # Corrupt the second answer only. The first path must not shade.
        if damage=="metric":
            struct.pack_into("<f",answers,128+92,.2)
        elif damage=="face":
            struct.pack_into("<I",answers,128+20,0xffffffff)
        elif damage=="stale":
            struct.pack_into("<I",answers,128,9000)
        elif damage is not None:
            raise ValueError("unrecognized negative control")
        p.stdin.write(answers)
        p.stdin.flush()
        state=read_exact(p.stdout,80)
        if damage:
            assert state==status
            assert read_exact(p.stdout,2*PATH_BYTES)==observation
            assert read_exact(p.stdout,32)==bytes(32)
        else:
            assert [struct.unpack_from("<I",state,i)[0] for i in (16,48)]==[2,2]
            status, settled = read_stage()
            assert [struct.unpack_from("<I",status,i)[0] for i in (16,48)]==[0,0]
            assert read_exact(p.stdout,32)==bytes(32)
            for i,(before,after) in enumerate(zip(split_paths(observation),split_paths(settled),strict=True)):
                assert struct.unpack_from("<f",after,172)[0]==1
                assert struct.unpack_from("<I",after,148)[0]==absorber
                assert struct.unpack_from("<I",after,156)[0]==0
                assert struct.unpack_from("<I",after,144)[0]==struct.unpack_from("<I",before,144)[0]
                ideal=[w*math.exp(-v*proofs[i].physical_distance_mm/depth)
                       for w,v in zip(struct.unpack_from("<3f",before,32),SIGMA_D,strict=True)]
                assert max(abs(w-z) for w,z in zip(struct.unpack_from("<3f",after,32),ideal,strict=True))<2e-6
            assert struct.unpack("<8f",read_exact(p.stdout,32))==(0.,0.,0.,1.)*2
        assert p.communicate(timeout=45)[0]==b"" and p.returncode==0


if __name__=="__main__":
    exe, = sys.argv[1:]
    run(exe)
    run(exe,reverse=True)
    for damage in ("metric","face","stale"):
        run(exe,damage=damage)
    print("Native intersect / claim / absorber shade: two packing orders verified; three incorrect batches unchanged.")
