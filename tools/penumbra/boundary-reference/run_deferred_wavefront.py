"""Round-trip an actual WGSL Ray into the exact CPU BVH and real wavefront shade.

Run with a compiled probe_deferred_wavefront binary. The defer selector is a
fixture, not Penumbra's production ambiguity detector. Tests primary exterior
opaque transport only; no result is used without proving a unique first hit.
"""
from fractions import Fraction
import struct
import subprocess
import sys

from boundary import Ray
from certified_bvh import CertifiedBvh


def fixture(z, armed, matte):
    camera = bytearray(8016)
    struct.pack_into("<4f", camera, 48, 0, 0, 1, 0)
    struct.pack_into("<4f", camera, 96, *([1.0] * 4 if matte else [0.0, 0.0, 0.0, 1.0]))
    struct.pack_into("<4I", camera, 112, 2, 1, 801, 9)
    struct.pack_into("<4I", camera, 7344, 11, 5, 4, 2)
    triangle = struct.pack("<36f", -4, -4, z, 1, 4, -4, z, 0, 0, 4, z, 0,
                           .25, .5, .75, 0 if matte else 4, *([0] * 20))
    node = struct.pack("<3fI3fI", -4, -4, z, 0, 4, 4, z, 1)
    return bytes(camera), triangle, node, struct.pack("<2I", armed, 173)


def run(binary, z, mode, *, matte=False):
    camera, geo, tree, control = fixture(z, mode != "ordinary", matte)
    with subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
        p.stdin.write(camera + geo + tree + control)
        p.stdin.flush()
        if mode == "ordinary":
            out, _ = p.communicate(timeout=50)
        else:
            assert p.stdout is not None
            receipt = p.stdout.read(48)
            assert len(receipt) == 48, ("missing native receipt", p.poll())
            obs = struct.unpack("<12I", receipt)
            assert obs[8:] == (1, 9, 26, 0), obs
            parked = p.stdout.read(176)
            assert len(parked) == 176
            assert struct.unpack_from("<3I", parked, 148) == (0xffffffff, 0, 0)
            assert struct.unpack_from("<4f", parked, 160) == (0, 0, 0, 0)
            origin = struct.unpack_from("<3f", parked)
            direction = struct.unpack_from("<3f", parked, 16)
            low = struct.unpack_from("<3f", parked, 128)
            ray = Ray(tuple(Fraction(a)+Fraction(b) for a,b in zip(origin,low,strict=True)),
                      tuple(map(Fraction,direction)))
            event = CertifiedBvh(geo,tree).first_event(ray).event
            assert event is not None and len(event.hits) == 1
            hit = event.hits[0]
            assert hit.t == -Fraction(z) and hit.triangle.primitive == 0
            answer = struct.pack("<3IfI", 172 if mode == "stale" else obs[1],
                                 8 if mode == "sample" else obs[9],
                                 1 if mode == "slot" else hit.triangle.primitive,
                                 float("nan") if mode == "nan" else float(hit.t),
                                 1 if mode == "wrong_path" else obs[11])
            out, _ = p.communicate(answer,timeout=50)
            assert len(out) >= 48
            resumed = struct.unpack_from("<12I",out)
            out = out[48:]
            if mode != "accepted":
                assert resumed[8] == 1 and out == parked + bytes(32), mode
                assert p.returncode == 0
                return None
            assert resumed[8] == 2, resumed
        assert p.returncode == 0 and len(out) == 384, (p.returncode, len(out))
        return out


if __name__ == "__main__":
    executable, = sys.argv[1:]
    normal = run(executable, -1.0, "ordinary")
    assert run(executable, -1.0, "accepted") == normal
    assert struct.unpack("<8f", normal[-32:]) == (1,2,3,1,1,2,3,1)
    matte = run(executable, -1.0, "ordinary", matte=True)
    assert run(executable, -1.0, "accepted", matte=True) == matte
    assert struct.unpack("<8f", matte[-32:]) == (.25,.5,.75,1,.25,.5,.75,1)
    for mode in ("stale", "sample", "slot", "nan", "wrong_path"):
        run(executable, -1.0, mode)
    close_z = -(2.0 ** -20)
    old = run(executable, close_z, "ordinary")
    exact = run(executable, close_z, "accepted")
    assert struct.unpack("<8f", old[-32:]) == (0,) * 8
    assert struct.unpack("<8f", exact[-32:]) == (1,2,3,1,0,0,0,0)
    assert old[176:352] == exact[176:352]  # untouched neighbouring path
    print("Ordinary/resumed emissive and two-bounce matte paths/film bitwise equal; five replies refused; "
          "exact sub-EPS hit reached real shade/film without changing its neighbour.")
