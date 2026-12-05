"""Private, read-only differential of camera-relative triangle packing.

Pass a trusted local capture with schema=penumbra-camera-anchor-local-v1,
a native world's vertices and triangle indices, suspect triangle index,
and a map of saved/animated plus one or more fixed_* anchors. Only counts
and aggregate areas are emitted, never coordinates or mesh identities.
A fixed anchor passing here is a candidate for the selected mesh only.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import stat
import struct

MAX_INPUT = 4 << 20
MAX_MESH = 32768
MAX_ANCHORS = 12
F32 = struct.Struct("<f")
STABLE_AREA_SQUARED = 1e-20


class Refused(ValueError):
    pass


def need(valid, message):
    if not valid:
        raise Refused(message)


def box_pairs(pairs):
    answer = {}
    for key, value in pairs:
        need(key not in answer, "duplicate input key")
        answer[key] = value
    return answer


def read_capture(path, trusted_pin):
    need(type(trusted_pin) is str and re.fullmatch(r"[a-f0-9]{64}", trusted_pin),
         "missing authorized private capture pin")
    need(path.is_file() and not path.is_symlink(), "not a regular private capture")
    flags = os.O_RDONLY | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_NOFOLLOW", 0)
    with os.fdopen(os.open(path, flags), "rb") as stream:
        props = os.fstat(stream.fileno())
        need(stat.S_ISREG(props.st_mode) and 0 < props.st_size <= MAX_INPUT, "private capture exceeds byte budget")
        data = stream.read(MAX_INPUT + 1)
    need(len(data) <= MAX_INPUT and len(data) == props.st_size, "private capture changed while reading")
    need(hashlib.sha256(data).hexdigest() == trusted_pin, "private capture does not match pin")
    return json.loads(data, object_pairs_hook=box_pairs)


def f32(n):
    return F32.unpack(F32.pack(n))[0]


def sub(a, b, rnd):
    return tuple(rnd(x-y) for x,y in zip(a,b,strict=True))


def cross(a, b, rnd):
    return tuple(rnd(rnd(a[i]*b[j])-rnd(a[j]*b[i])) for i,j in ((1,2),(2,0),(0,1)))


def normal(tri, rnd):
    a,b,c = tri
    return cross(sub(b,a,rnd),sub(c,a,rnd),rnd)


def square32(x):
    answer = 0.
    for a in x:
        answer = f32(answer + f32(a*a))
    return answer


def identity(a):
    return a


def model(tri, n64):
    start = normal(tri, f32)
    if square32(start) > f32(STABLE_AREA_SQUARED):
        return "ordinary"
    # Match the Tiled Final opaque fallback: only cyclic permutations
    # are tested. This never repairs geometry or changes vertices.
    area_sq = sum(x*x for x in n64)
    if area_sq > STABLE_AREA_SQUARED:
        for i,j,k in ((1,2,0),(2,0,1)):
            rotated = normal((tri[i],tri[j],tri[k]), f32)
            delta = sum((x-y)**2 for x,y in zip(rotated,n64,strict=True))
            if square32(rotated) > f32(STABLE_AREA_SQUARED) and delta < area_sq/64.:
                return "cyclic"
    return "packed_pair_collapsed" if len(set(tri)) < 3 else "packed_cross_rejected"


def vectors(rows, label, maximum):
    need(type(rows) is list and 0 < len(rows) <= maximum, f"invalid {label} inventory")
    for p in rows:
        need(type(p) is list and len(p) == 3 and all(type(x) in (float,int)
             and abs(x) <= 1e6 and math.isfinite(x) for x in p), f"invalid {label} vector")
    return [tuple(map(float,p)) for p in rows]


def audit(capture):
    need(type(capture) is dict and set(capture) == {"schema","vertices","triangles","suspect","anchors"}
         and capture["schema"] == "penumbra-camera-anchor-local-v1", "unknown private capture contract")
    vertices = vectors(capture["vertices"],"world",MAX_MESH)
    triangles = capture["triangles"]
    need(type(triangles) is list and 0 < len(triangles) <= MAX_MESH
         and all(type(t) is list and len(t) == 3 and
                 all(type(i) is int and 0 <= i < len(vertices) for i in t) for t in triangles),
         "invalid captured triangle indices")
    suspect = capture["suspect"]
    need(type(suspect) is int and 0 <= suspect < len(triangles), "invalid private witness index")
    anchors = capture["anchors"]
    need(type(anchors) is dict and {"saved","animated"} <= set(anchors)
         and all(re.fullmatch(r"saved|animated|fixed_[a-z0-9_]{1,28}",k) for k in anchors)
         and 3 <= len(anchors) <= MAX_ANCHORS, "invalid named anchor selection")
    origins = vectors(list(anchors.values()),"anchor",MAX_ANCHORS)
    n64 = [normal([vertices[i] for i in t], identity) for t in triangles]
    report = {}
    for name, anchor in zip(anchors,origins,strict=True):
        local = [sub(p,anchor,identity) for p in vertices]
        need(all(abs(x) <= 10_000. for p in local for x in p), "outside native relative extent")
        packed = [tuple(f32(x) for x in p) for p in local]
        tri = [tuple(packed[i] for i in t) for t in triangles]
        modes = [model(t,n) for t,n in zip(tri,n64,strict=True)]
        # Separate storage quantization from f32 cross arithmetic over the
        # exact same stored words. Area is half the normal's magnitude.
        retained_area = math.hypot(*normal(tri[suspect],identity))*0.5
        rounded_area = math.hypot(*normal(tri[suspect],f32))*0.5
        absolute_error = max(math.dist(a,b) for a,b in zip(local,packed,strict=True))
        report[name] = {"suspect_packed_vertices_distinct":len(set(tri[suspect])),
                        "suspect_area_packed_words_f64_mm2":retained_area,
                        "suspect_area_native_order_f32_mm2":rounded_area,
                        "suspect_result":modes[suspect],
                        "mesh_ordinary":modes.count("ordinary"),
                        "mesh_cyclic":modes.count("cyclic"),
                        "mesh_packed_pair_collapses":modes.count("packed_pair_collapsed"),
                        "mesh_packed_cross_refusals":modes.count("packed_cross_rejected"),
                        "mesh_max_euclidean_rounding_mm":absolute_error}
    return {"scope":"opaque_mesh_cpu_packing_differential_only", "mesh_triangle_count":len(triangles),
            "suspect_f64_world_area_mm2":math.hypot(*n64[suspect])*0.5, "anchors":report,
            "render_qualified":False, "optical_separation_qualified":False}


def main(argv=None):
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("private_capture",type=Path)
    cli.add_argument("trusted_sha256")
    args = cli.parse_args(argv)
    try:
        vs = audit(read_capture(args.private_capture,args.trusted_sha256))
    except (OSError,ValueError,TypeError,OverflowError,RecursionError):
        cli.exit(2,"Camera anchor audit refused; check approved local capture and profile.\n")
    print(json.dumps(vs,indent=2,allow_nan=False))


if __name__ == "__main__":
    main()
