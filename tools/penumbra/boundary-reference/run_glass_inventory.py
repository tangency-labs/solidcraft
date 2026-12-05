"""Full small native inventory: compare automatic deferrals against exact geometry."""
from fractions import Fraction
import struct
import subprocess
import sys

from boundary import Unresolved, intersection
from certified_bvh import CertifiedBvh
from owned_glass_exit import certify_owned_exit
from run_deferred_glass_wavefront import PATH_BYTES, path_ray, read_exact, run, scene, split_paths
from transport_history import Step

DEPTH = .25
EARLY = -1. - 2.**-22
EXIT = -1. - DEPTH
TREE = 1 << 31


def inspect(executable, z, *, reverse=False, limit=16, extras=0, overflow=0, oblique=False, spine=0):
    camera, geo, tree = scene(DEPTH, blocker=z, reverse=reverse, extras=extras, oblique=oblique, spine=spine)
    snapshot = CertifiedBvh(geo, tree)
    count = len(geo)//144
    payload = (camera + struct.pack("<2I",count,len(tree)//32)
               + geo + tree + struct.pack("<2I",2,limit))
    inventory = [snapshot._triangle(i) for i in range(count)]
    blocker, = [face for face in inventory if face.material == "opaque" and face.vertices[0][0] < 0]
    if extras and not spine:
        assert len(tree)//32 > (limit & ~TREE)  # a successful proof requires pruning
    with subprocess.Popen([executable,"--glass"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
        p.stdin.write(payload)
        p.stdin.flush()
        primary = read_exact(p.stdout,80)
        assert not any(struct.unpack_from("<I",primary,k)[0] for k in (8,16,48))
        cameras = [path_ray(path) for path in split_paths(read_exact(p.stdout,2*PATH_BYTES))]
        status = read_exact(p.stdout,80)
        paths = split_paths(read_exact(p.stdout,2*PATH_BYTES))
        if overflow:
            assert struct.unpack_from("<I",status,8)[0] == overflow
            assert not any(struct.unpack_from("<I",status,k)[0] for k in (16,48))
            assert read_exact(p.stdout,32) == bytes(32)
        else:
            assert struct.unpack_from("<I",status,8)[0] == 0
            nominal = []
            reasons = []
            for i,(path, camera_ray) in enumerate(zip(paths,cameras,strict=True)):
                original = snapshot.first_event(camera_ray).event
                assert original.kind == "glass-entry" and len(original.hits) == 1
                source = original.hits[0].triangle.primitive
                current = path_ray(path)
                prefix = [Step((source,), "transmit", current.direction)]
                geometric = intersection(original.next_ray(current.direction),blocker)
                assert geometric is not None
                assert geometric.t == (Fraction(-1)-Fraction(z)) / abs(current.direction[2])
                try:
                    proof = certify_owned_exit(snapshot,camera_ray,prefix,current,1)
                except Unresolved:
                    assert z >= EXIT, z
                else:
                    assert z < EXIT, z
                    assert geometric.t > proof.travel.enclose()[0][1]
                row = struct.unpack_from("<8I",status,16+32*i)
                if limit:
                    assert row[0] == 1 and row[4] == source
                    picked = inventory[row[6]]
                    nominal.append(picked.material)
                    reasons.append(row[7])
                else:
                    assert row[0] == 0  # old check passes the wrong exit
                    picked = inventory[struct.unpack_from("<I",path,148)[0]]
                    nominal.append(picked.material)
            if z != EXIT:
                assert nominal == ["dielectric"]*2
            if limit:
                if z == EARLY:
                    assert reasons == [3,3]  # provable nominal is not the first event
                elif z == EXIT:
                    assert all(reason in (2,3) for reason in reasons)  # tie does not shade
                else:
                    assert reasons == [4,4]  # later facet excluded; source still unproved
                # A refusal from the exact host never commits any other slot.
                p.stdin.write(bytes(256))
                p.stdin.flush()
                assert read_exact(p.stdout,80) == status
                assert split_paths(read_exact(p.stdout,2*PATH_BYTES)) == paths
                assert read_exact(p.stdout,32) == bytes(32)
            else:
                p.stdin.close()
                p.stdin = None
                # Only a counterfactual observation; no image is exported.
                remaining, _ = p.communicate(timeout=50)
                assert len(remaining) == 80 + 2*PATH_BYTES + 32 + 32
                assert p.returncode == 0
                return
        assert not p.communicate(timeout=50)[0] and p.returncode == 0


def check_modified_leaf_refused():
    # Keep ranges and the parent valid, but move one leaf away from its own geometry.
    _, geo, tree = scene(DEPTH, blocker=EARLY, extras=192)
    bad = bytearray(tree)
    for i, row in enumerate(struct.iter_unpack("<3fI3fI",tree)):
        if row[-1] and row[0] >= 20.:
            struct.pack_into("<f",bad,32*i,row[0]+.25)
            break
    else:
        raise AssertionError("no separated leaf")
    try:
        CertifiedBvh(geo,bytes(bad))
    except Unresolved as exc:
        assert "vertex" in str(exc)
    else:
        raise AssertionError("host accepted a leaf that omitted packed geometry")


if __name__ == "__main__":
    exe, = sys.argv[1:]
    check_modified_leaf_refused()
    _, control = run(exe, DEPTH, expect_pause=False)
    for reverse in (False,True):
        assert run(exe, DEPTH, expect_pause=True, reverse=reverse,
                   inventory_limit=16, expected_reason=4) == (2,control)
        inspect(exe, EARLY, reverse=reverse, limit=0)
        inspect(exe, EARLY, reverse=reverse)
        inspect(exe, EXIT, reverse=reverse)
        inspect(exe, EXIT-.125, reverse=reverse)
        inspect(exe, EARLY, reverse=reverse, limit=12, overflow=2)
        for z in (EARLY,EXIT,EXIT-.125):
            inspect(exe,z,reverse=reverse,limit=TREE|32,extras=192)
        for z in (EARLY,EXIT-.125):
            inspect(exe,z,reverse=reverse,limit=TREE|32,extras=192,oblique=True)
        # Exhaust the walk in a scene with no earlier rival: never fall back
        # on the nominal exit if the required walk cannot complete.
        inspect(exe,EXIT-.125,reverse=reverse,limit=TREE|1,extras=192,overflow=4)
        assert run(exe,DEPTH,expect_pause=True,reverse=reverse,extras=192,
                   inventory_limit=TREE|32,expected_reason=4) == (2,control)
    # All pending nodes are disjoint distractors; the near left spine
    # requires more live entries than the fixture's stack can hold. The
    # node budget alone is generous enough for this complete exact tree.
    inspect(exe,EXIT-.125,limit=TREE|512,extras=64,spine=18,overflow=8)
    print("Both packed orders: earlier sub-EPS opaque, exact tie, later opaque, distinct visit/stack overflow. "
          "Pruned 205-facet BVH and linear control agree. Certified fallback preserves native linear RGBA bitwise.")
