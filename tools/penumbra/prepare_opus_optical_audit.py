#!/usr/bin/env python3
"""Stage private original optical mesh payloads for a body-local Penumbra audit.

Input must be SolidCraft's saved archive plus its native render.scene
inventory and render.settings.get response. Never publish staged geometry.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import zipfile
import numpy as np


from opus_release_gates import need

_WORLD_CANDIDATE_MARGIN = 0.001
_PLACEMENT_TOLERANCE = 1e-8


def close_bounds(a, b, margin):
    return not ((a[0]-b[1] > margin).any() or (b[0]-a[1] > margin).any())


def retained_bounds(packed_vertices):
    # Read the same F32 coordinates that are written to the staged receipt.
    if not np.isfinite(packed_vertices).all():
        raise ValueError("nonfinite staged optical coordinates")
    values = packed_vertices.reshape(-1,3)
    return np.stack((values.min(axis=0), values.max(axis=0))).astype(np.float64)


def candidate_pair(world_a, packed_a, world_b, packed_b):
    return (close_bounds(world_a, world_b, _WORLD_CANDIDATE_MARGIN)
            or close_bounds(packed_a, packed_b, 0.0))


def provisional_packed_bounds(world_bounds, camera):
    # Before decoding an opaque source mesh, cover the admitted native-vs-
    # archive AABB discrepancy with directed world bounds. F32 conversion is
    # monotonic: equal rounded extrema are deliberately still candidates.
    lower = np.nextafter(world_bounds[0] - _PLACEMENT_TOLERANCE, -np.inf)
    upper = np.nextafter(world_bounds[1] + _PLACEMENT_TOLERANCE, np.inf)
    packed = (np.stack((lower, upper))-camera).astype("<f4")
    if not np.isfinite(packed).all():
        raise ValueError("nonfinite provisional optical bounds")
    return packed.astype(np.float64)


def mine(design, inventory, shot, out, world_pairs=False, other_candidates=False, full_retained=False):
    world_pairs = world_pairs or other_candidates or full_retained
    inputs = (design, inventory, shot)
    def digest(p):
        with p.open("rb") as f:
            return hashlib.file_digest(f, "sha256").hexdigest()
    before = [digest(p) for p in inputs]
    rows = json.loads(inventory.read_text())["bodies"]
    authored = json.loads(shot.read_text())
    bindings = authored["setup"]["optics"]
    need(isinstance(bindings, list) and 0 < len(bindings) <= 64, "optical bindings exceed staging limits")
    key = lambda t: json.dumps(t, sort_keys=True, separators=(",", ":"))
    index = {key(r["stable_target"]):r for r in rows if r.get("stable_target") is not None}
    need(len(set(key(b["target"]) for b in bindings)) == len(bindings), "duplicate optical binding target")
    out.mkdir()
    with zipfile.ZipFile(design) as archive:
        need(archive.getinfo("document.json").file_size < 32 << 20, "archived metadata exceeds staging budget")
        doc = json.loads(archive.read("document.json"))
        need(doc["render"]["setups"][authored["name"]]["optics"] == bindings, "authored optics do not match selected archive setup")
        features = {f["id"]: f for f in doc["features"]}
        need(len(features)==len(doc["features"]), "duplicate archived feature ID")
        occurrences = {o["id"]: o for o in doc["occurrences"]}
        need(len(occurrences)==len(doc["occurrences"]), "duplicate archived occurrence ID")
        receipts = []
        world_bounds = []
        camera = np.array(authored["setup"]["camera"]["target"], dtype=np.float64)
        def source(target):
            # Exact stable identity; never infer by similar shape or duplicate title.
            candidates = [r for r in rows if r.get("stable_target") == target]
            need(len(candidates) == 1, "no unique inventory target")
            r = index[key(target)]
            feature = features[target["feature"]]
            if target["occurrence_path"]:
                need(occurrences[target["occurrence_path"][-1]]["component"] == target["component"], "occurrence component mismatch")
            mesh, = [m for m in feature["meshes"] if m["name"] == target["definition"]]
            blob = mesh["mesh_blob"]
            need(blob.startswith("blobs/") and blob.endswith(".mesh"), "invalid archive mesh path")
            info = archive.getinfo(blob)
            need(info.file_size < 32 << 20, "mesh exceeds staging budget")
            body = archive.read(blob)
            need(Path(blob).stem == hashlib.sha256(body).hexdigest(), "mesh blob digest mismatch")
            magic, n, m = struct.unpack_from("<8sQQ",body)
            need(magic in (b"SCMESH01",b"SCMESH02") and n%3 == m%3 == 0, "invalid mesh declaration")
            extra = struct.unpack_from("<Q",body,24)[0] if magic.endswith(b"02") else 0
            start = 32 if magic.endswith(b"02") else 24
            need(len(body) == start + n*8 + m*4 + extra*8, "mesh byte count mismatch")
            p = np.frombuffer(body,dtype="<f8",count=n,offset=start).reshape(-1,3)
            ix = np.frombuffer(body,dtype="<u4",count=m,offset=start+n*8).reshape(-1,3)
            need(np.max(ix) < len(p) and np.isfinite(p).all(), "invalid mesh indices or vertex coordinates")
            need(len(ix)==r["triangles"] and len(ix)<=100_000, "mesh face count mismatch or limit exceeded")
            return p, ix, r

        def world_capture(p, ix, r, target, base, retained_only=False):
            # The archive stores column-major transforms. A row vector
            # therefore applies child first, then its ancestor matrix.
            column_major = np.eye(4)
            parent = 0
            for oid in target["occurrence_path"]:
                occ = occurrences[oid]
                need(occ["parent"] == parent, "invalid occurrence path parent")
                transform = np.array(occ["transform"],dtype=np.float64)
                need(transform.shape==(4,4) and np.isfinite(transform).all(), "invalid saved occurrence transform")
                need(np.array_equal(transform[:,3],[0,0,0,1]), "unsupported affine placement layout")
                basis=transform[:3,:3]
                need(np.allclose(basis@basis.T,np.eye(3),atol=1e-9,rtol=0) and np.linalg.det(basis)>0, "non-rigid occurrence placement")
                column_major = transform @ column_major
                parent = occ["component"]
            world = p @ column_major[:3,:3] + column_major[3,:3]
            actual = np.stack((world[np.unique(ix)].min(axis=0),world[np.unique(ix)].max(axis=0)))
            native = np.array([r["bounds"]["min"],r["bounds"]["max"]],dtype=np.float64)
            # Stable IDs select the placement; its archive-space bounds must
            # agree with inventory. Equal bounds alone do not authenticate
            # an occurrence transform or prove matching retained bytes.
            need(np.allclose(actual,native,rtol=0,atol=_PLACEMENT_TOLERANCE), "archive and inventory bounds differ")
            local = world[ix]-camera
            packed = local.astype("<f4")
            bounds = retained_bounds(packed)
            formats = [("world32","PENCERT1",packed)]
            if not retained_only:
                formats.append(("world64","PENWIT01",local.astype("<f8")))
            for suffix,magic,words in formats:
                with (out / f"{base}.{suffix}").open("xb") as f:
                    f.write(magic.encode())
                    f.write(words.tobytes())
            return native,bounds,float(np.max(np.abs(actual-native)))


        for i, binding in enumerate(bindings):
            target = binding["target"]
            p, ix, r = source(target)
            # This is deliberately a body-local retained-F32 pre-audit.
            # It does NOT use solved occurrence transforms or the shot camera.
            used=p[np.unique(ix)]
            anchor=(used.min(axis=0)+used.max(axis=0))*0.5
            retained=(p[ix]-anchor).astype("<f4")
            label=f"shell-{i:02}.tri"
            with (out/label).open("xb") as f:
                f.write(b"PENCERT1")
                f.write(retained.tobytes())
            if len(ix) <= 128:
                with (out / f"shell-{i:02}.tri64").open("xb") as f:
                    f.write(b"PENWIT01")
                    f.write(p[ix].astype("<f8").tobytes())
            if world_pairs:
                world_bounds.append(world_capture(p,ix,r,target,f"shell-{i:02}",retained_only=full_retained))
            receipts.append({"local_id":label,"stable_target":target,"triangles":len(ix)})
        if full_retained:
            optical = {key(b["target"]) for b in bindings}
            need(len(index) == len(rows) <= 1024, "invalid retained body inventory")
            need(sum(r["triangles"] for r in rows) <= 2_000_000, "retained triangle budget exceeded")
            manifest = [f"glass shell-{i:02}.world32" for i in range(len(bindings))]
            counts = []
            for i, r in enumerate(r for r in rows if key(r["stable_target"]) not in optical):
                target = r["stable_target"]
                p, ix, verified = source(target)
                need(verified is r, "optical lookup returned a different inventory row")
                base = f"opaque-{i:03}"
                _, _, error = world_capture(p, ix, r, target, base, retained_only=True)
                manifest.append(f"opaque {base}.world32")
                counts.append(error)
            need(len(manifest) == len(rows), "retained manifest count mismatch")
            (out / "private-retained-manifest.txt").write_text("\n".join(manifest) + "\n")
            print(json.dumps({"retained_placements_verified": len(manifest),
                              "max_opaque_aabb_error_mm": max(counts, default=0.0),
                              "retained_archive_triangles": sum(r["triangles"] for r in rows)}))
        if other_candidates:
            optical = {key(b["target"]) for b in bindings}
            other = []
            for r in rows:
                if key(r.get("stable_target")) in optical:
                    continue
                bounds = np.array([r["bounds"]["min"],r["bounds"]["max"]],dtype=np.float64)
                coarse = provisional_packed_bounds(bounds, camera)
                hits = [i for i,(a,packed_a,_) in enumerate(world_bounds)
                        if candidate_pair(a, packed_a, bounds, coarse)]
                if hits:
                    other.append((r,hits))
            need(len(other)<=1024 and sum(len(hits) for _,hits in other)<=4096, "optical pair budget exceeded")
            need(sum(r["triangles"] for r,_ in other)<=2_000_000, "optical pair staging geometry budget exceeded")
            other_pairs=[]
            max_error=0.
            for i,(r,hits) in enumerate(other):
                target=r.get("stable_target")
                need(isinstance(target,dict), "missing opaque stable target")
                p,ix,verified=source(target)
                need(verified is r, "opaque lookup returned a different inventory row")
                base=f"other-{i:03}"
                bounds,packed,error=world_capture(p,ix,r,target,base)
                max_error=max(max_error,error)
                for hit in hits:
                    a,pa,_ = world_bounds[hit]
                    if candidate_pair(a,pa,bounds,packed):
                        other_pairs.append([f"shell-{hit:02}",base])
            (out/"private-other-pairs.json").write_text(json.dumps(other_pairs)+"\n")
            print(json.dumps({"other_pairs":len(other_pairs),"other_placements_verified":len(other),
                              "other_triangles":sum(r["triangles"] for r,_ in other),"max_other_aabb_error_mm":max_error}))
    if world_pairs:
        pairs = []
        for i,(a,pa,_) in enumerate(world_bounds):
            for j,(b,pb,_) in enumerate(world_bounds[:i]):
                if candidate_pair(a,pa,b,pb):
                    pairs.append([f"shell-{j:02}",f"shell-{i:02}"])
        (out/"private-pairs.json").write_text(json.dumps(pairs)+"\n")
        print(json.dumps({"world_bounds_verified":len(world_bounds),
                          "max_world_aabb_error_mm":max(e for _,_,e in world_bounds),"conservative_optical_pairs":len(pairs)}))
    need(before == [digest(p) for p in inputs], "audit source changed during staging")
    (out/"private-manifest.json").write_text(json.dumps(receipts,indent=2)+"\n")
    print(json.dumps({"shells":len(receipts),"authored_counts_match_native_inventory":True,
                      "triangles":sum(r["triangles"] for r in receipts),"source_files_unchanged":True}))


if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("design","inventory","shot","new_output_directory"):p.add_argument(n,type=Path)
    p.add_argument("--world-pairs",action="store_true")
    p.add_argument("--other-candidates",action="store_true")
    p.add_argument("--full-retained", action="store_true", help="Stage all original camera-relative Float32 triangles privately")
    a=p.parse_args()
    if a.other_candidates and a.full_retained:
        p.error("--other-candidates and --full-retained are separate staging modes")
    mine(a.design,a.inventory,a.shot,a.new_output_directory,a.world_pairs,a.other_candidates,a.full_retained)
