"""Closed mesh exit: native WGSL uncertainty -> exact owned exit -> real shade."""
from fractions import Fraction
import math
import struct
import subprocess
import sys

from boundary import Ray
from certified_bvh import CertifiedBvh
from owned_glass_exit import certify_owned_exit
from transport_history import Step
from run_deferred_wavefront import fixture

PATH_BYTES = 176
SIGMA_D = (0.25, 0.5, 1.0)


def scene(depth, *, reverse=False):
    camera, _, _, _ = fixture(-1.0, False, True)
    camera = bytearray(camera)
    struct.pack_into("<4f", camera, 0, 0, .5, 0, 0)
    struct.pack_into("<I", camera, 120, 804)
    struct.pack_into("<4I", camera, 128, 1, 0, 1, 0)
    struct.pack_into("<4f", camera, 160, -4, -4, -1-depth, 1)
    struct.pack_into("<4f", camera, 176, 4, 4, -1, -1)  # closed triangle mesh, not analytic
    front = [(-4,-4,-1), (4,-4,-1), (4,4,-1), (-4,4,-1)]
    back = [(x,y,z-depth) for x,y,z in front]
    faces = [front, back[::-1]]
    for i in range(4):
        j = (i+1) % 4
        faces.append([front[i], back[i], back[j], front[j]])
    source = [(k, (quad[0],quad[i],quad[i+1]))
              for k,quad in enumerate(faces,1) for i in (1,2)]
    if reverse:
        source.reverse()
    triangles, nodes = [], [None]

    def build(group, at):
        points = [p for _,tri in group for p in tri]
        lo = [min(p[k] for p in points) for k in range(3)]
        hi = [max(p[k] for p in points) for k in range(3)]
        if len(group) <= 4:
            start, count = len(triangles), len(group)
            triangles.extend(group)
        else:
            start, count = len(nodes), 0
            nodes.extend([None,None])
            mid = len(group)//2
            build(group[:mid], start)
            build(group[mid:], start+1)
        nodes[at] = struct.pack("<3fI3fI", *lo, start, *hi, count)

    build(source, 0)
    geometry = bytearray()
    for plane,(a,b,c) in triangles:
        geometry.extend(struct.pack("<36f", *a,1,*b,0,*c,0,
                                    1,1,1,0, plane,0,0,0, *([0]*12),
                                    *(v/depth for v in SIGMA_D),1.52))
    return bytes(camera), bytes(geometry), b"".join(nodes)


def path_ray(path):
    hi = struct.unpack_from("<3f",path,0)
    lo = struct.unpack_from("<3f",path,128)
    direction = struct.unpack_from("<3f",path,16)
    return Ray.from_words(hi,lo,direction)


def split_paths(data):
    return [data[i*PATH_BYTES:(i+1)*PATH_BYTES] for i in range(2)]


def read_exact(pipe,n):
    data = pipe.read(n)
    assert len(data) == n, (len(data),n)
    return data


def run(executable, depth, *, expect_pause, reverse=False, corrupt=None, capacity=2):
    camera, geometry, tree = scene(depth,reverse=reverse)
    snapshot = CertifiedBvh(geometry, tree)
    incident_rays, entries = [], []
    count = 0
    payload = (camera + struct.pack("<2I",len(geometry)//144,len(tree)//32)
               + geometry + tree + struct.pack("<2I",capacity,0))
    with subprocess.Popen([executable,"--glass"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
        p.stdin.write(payload)
        p.stdin.flush()
        for bounce in range(3):
            status = read_exact(p.stdout,80)
            observed = read_exact(p.stdout,2*PATH_BYTES)
            paths = split_paths(observed)
            overflow = struct.unpack_from("<I",status,8)[0]
            if capacity == 1 and bounce == 1 and expect_pause:
                assert overflow == 1 and struct.unpack_from("<I",status,16)[0] == 1
                assert read_exact(p.stdout,32) == bytes(32)
                assert not p.communicate(timeout=50)[0] and p.returncode == 0
                return None
            assert not overflow
            entries_words = [struct.unpack_from("<8I",status,i) for i in (16,48)]
            active = [i for i,lane in enumerate(entries_words) if lane[0] == 1]
            assert active == ([0,1] if bounce == 1 and expect_pause else []), (bounce,entries_words)
            if bounce == 0:
                for path in paths:
                    incident = path_ray(path)
                    event = snapshot.first_event(incident).event
                    assert event is not None and event.kind == "glass-entry"
                    assert len(event.hits) == 1
                    assert struct.unpack_from("<I",path,148)[0] == event.hits[0].triangle.primitive
                    assert struct.unpack_from("<f",path,76)[0] == float(event.hits[0].t)
                    incident_rays.append(incident)
                    entries.append(event)
            if bounce == 1:
                answers = bytearray(64)
                for i,path in enumerate(paths):
                    current = path_ray(path)
                    owner = struct.unpack_from("<f",path,172)[0]
                    assert owner == 1 and current.origin == entries[i].point, (i, owner, current, entries[i].point)
                    source_slot = entries[i].hits[0].triangle.primitive
                    # Reprove over all packed geometry with the real retained
                    # camera direction and post-shade direction. The native
                    # slot is a cross-check, not authority to consume zero.
                    prefix = [Step((source_slot,), "transmit", current.direction)]
                    exit_proof = certify_owned_exit(snapshot,incident_rays[i],prefix,current,owner)
                    travel = exit_proof.exact_legacy_distance()
                    assert Fraction(travel) == Fraction(depth)
                    # Verify the scalar WGSL reconstruction on this exact
                    # axis-aligned fixture, not just its provenance.
                    assert current.at(Fraction(travel)) == exit_proof.endpoint.hi
                    if i not in active:
                        assert struct.unpack_from("<I",path,148)[0] == exit_proof.primitive
                        continue
                    state,epoch,sample,pixel,source,owner_bits,_,reason = entries_words[i]
                    assert (state, epoch, sample, pixel, reason) == (1,9001,9,26+i,1)
                    assert source == exit_proof.source
                    assert owner_bits == struct.unpack("<I",struct.pack("<f",owner))[0]
                    struct.pack_into("<6IfI",answers,i*32,epoch,sample,pixel,source,owner_bits,
                                     exit_proof.primitive,travel,1)
                if active:
                    if corrupt == "stale-second":
                        struct.pack_into("<I",answers,32,9000)
                    elif corrupt == "source-second":
                        struct.pack_into("<I",answers,44,0xffffffff)
                    elif corrupt == "crossed":
                        answers[:] = answers[32:] + answers[:32]
                    p.stdin.write(answers)
                    p.stdin.flush()
                    reply = read_exact(p.stdout,80)
                    if corrupt:
                        assert reply == status
                        assert read_exact(p.stdout,2*PATH_BYTES) == observed
                        assert read_exact(p.stdout,32) == bytes(32)
                        assert not p.communicate(timeout=50)[0] and p.returncode == 0
                        return None
                    assert [struct.unpack_from("<I",reply,i)[0] for i in (16,48)] == [2,2]
                    count += len(active)
            if bounce == 2:
                for path in paths:
                    assert struct.unpack_from("<f",path,172)[0] == 0
                    assert struct.unpack_from("<I",path,148)[0] == 0xffffffff
                    assert struct.unpack_from("<I",path,156)[0] == 0
        data = read_exact(p.stdout,32)
        assert not p.communicate(timeout=50)[0] and p.returncode == 0
    values = struct.unpack("<8f",data)
    ideal = (*map(lambda v: math.exp(-v), SIGMA_D), 1.0) * 2
    assert max(map(lambda x: abs(x[0]-x[1]),zip(values,ideal,strict=True))) < 3e-6, values
    return count, data


if __name__ == "__main__":
    exe, = sys.argv[1:]
    fast, normal = run(exe,.25,expect_pause=False)
    assert fast == 0
    narrow = 2.0 ** -22
    paused, exact = run(exe,narrow,expect_pause=True)
    assert paused == 2
    assert run(exe,narrow,expect_pause=True,reverse=True) == (2,exact)
    assert normal == exact
    for error in ("stale-second","source-second","crossed"):
        run(exe,narrow,expect_pause=True,corrupt=error)
    run(exe,narrow,expect_pause=True,capacity=1)
    print("Two automatic inside-glass deferrals reached native exit/shade. "
          "Linear RGB/alpha match thick glass bitwise; reversed packing matches; "
          "three invalid batches and an overflow never shaded or accumulated.")
