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


def mine(design, inventory, shot, out, world_pairs=False):
    inputs = (design, inventory, shot)
    def digest(p):
        with p.open("rb") as f:
            return hashlib.file_digest(f, "sha256").hexdigest()
    before = [digest(p) for p in inputs]
    rows = json.loads(inventory.read_text())["bodies"]
    authored = json.loads(shot.read_text())
    bindings = authored["setup"]["optics"]
    assert isinstance(bindings, list) and 0 < len(bindings) <= 64
    key = lambda t: json.dumps(t, sort_keys=True, separators=(",", ":"))
    index = {key(r["stable_target"]):r for r in rows if r.get("stable_target") is not None}
    assert len(set(key(b["target"]) for b in bindings)) == len(bindings)
    out.mkdir()
    with zipfile.ZipFile(design) as archive:
        assert archive.getinfo("document.json").file_size < 32 << 20
        doc = json.loads(archive.read("document.json"))
        assert doc["render"]["setups"][authored["name"]]["optics"] == bindings
        features = {f["id"]: f for f in doc["features"]}
        assert len(features)==len(doc["features"])
        occurrences = {o["id"]: o for o in doc["occurrences"]}
        assert len(occurrences)==len(doc["occurrences"])
        receipts = []
        world_bounds = []
        camera = np.array(authored["setup"]["camera"]["target"], dtype=np.float64)
        for i, binding in enumerate(bindings):
            target = binding["target"]
            # Exact stable identity; never infer by similar shape or duplicate title.
            candidates = [r for r in rows if r.get("stable_target") == target]
            assert len(candidates) == 1
            r = index[key(target)]
            feature = features[target["feature"]]
            if target["occurrence_path"]:
                assert occurrences[target["occurrence_path"][-1]]["component"] == target["component"]
            mesh, = [m for m in feature["meshes"] if m["name"] == target["definition"]]
            blob = mesh["mesh_blob"]
            info = archive.getinfo(blob)
            assert info.file_size < 32 << 20
            body = archive.read(blob)
            assert Path(blob).stem == hashlib.sha256(body).hexdigest()
            magic, n, m = struct.unpack_from("<8sQQ",body)
            assert magic in (b"SCMESH01",b"SCMESH02") and n%3 == m%3 == 0
            extra = struct.unpack_from("<Q",body,24)[0] if magic.endswith(b"02") else 0
            start = 32 if magic.endswith(b"02") else 24
            assert len(body) == start + n*8 + m*4 + extra*8
            p = np.frombuffer(body,dtype="<f8",count=n,offset=start).reshape(-1,3)
            ix = np.frombuffer(body,dtype="<u4",count=m,offset=start+n*8).reshape(-1,3)
            assert np.max(ix) < len(p) and np.isfinite(p).all()
            assert len(ix)==r["triangles"] and len(ix)<=100_000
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
                # The archive stores column-major transforms. A row vector
                # therefore applies child first, then its ancestor matrix.
                column_major = np.eye(4)
                parent = 0
                for oid in target["occurrence_path"]:
                    occ = occurrences[oid]
                    assert occ["parent"] == parent
                    transform = np.array(occ["transform"],dtype=np.float64)
                    assert transform.shape==(4,4) and np.isfinite(transform).all()
                    assert np.array_equal(transform[:,3],[0,0,0,1])
                    basis=transform[:3,:3]
                    assert np.allclose(basis@basis.T,np.eye(3),atol=1e-9,rtol=0) and np.linalg.det(basis)>0
                    column_major = transform @ column_major
                    parent = occ["component"]
                world = p @ column_major[:3,:3] + column_major[3,:3]
                actual = np.stack((world[np.unique(ix)].min(axis=0),world[np.unique(ix)].max(axis=0)))
                native = np.array([r["bounds"]["min"],r["bounds"]["max"]],dtype=np.float64)
                # Refuse stale or incorrectly interpreted placements. There
                # is no body-name/AABB-only correspondence fallback.
                assert np.allclose(actual,native,rtol=0,atol=1e-8), label
                world_bounds.append((native,float(np.max(np.abs(actual-native)))))
                for suffix,magic,bits in [("world32","PENCERT1","<f4"),("world64","PENWIT01","<f8")]:
                    with (out / f"shell-{i:02}.{suffix}").open("xb") as f:
                        f.write(magic.encode())
                        f.write((world[ix]-camera).astype(bits).tobytes())
            receipts.append({"local_id":label,"stable_target":target,"triangles":len(ix)})
    if world_pairs:
        pairs = []
        for i,(a,_) in enumerate(world_bounds):
            for j,(b,_) in enumerate(world_bounds[:i]):
                if not ((a[0]-b[1]>0.001).any() or (b[0]-a[1]>0.001).any()):
                    pairs.append([f"shell-{j:02}",f"shell-{i:02}"])
        (out/"private-pairs.json").write_text(json.dumps(pairs)+"\n")
        print(json.dumps({"world_bounds_verified":len(world_bounds),
                          "max_world_aabb_error_mm":max(e for _,e in world_bounds),"conservative_optical_pairs":len(pairs)}))
    assert before == [digest(p) for p in inputs]
    (out/"private-manifest.json").write_text(json.dumps(receipts,indent=2)+"\n")
    print(json.dumps({"shells":len(receipts),"authored_counts_match_native_inventory":True,
                      "triangles":sum(r["triangles"] for r in receipts),"source_files_unchanged":True}))


if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    for n in ("design","inventory","shot","new_output_directory"):p.add_argument(n,type=Path)
    p.add_argument("--world-pairs",action="store_true")
    a=p.parse_args()
    mine(a.design,a.inventory,a.shot,a.new_output_directory,a.world_pairs)
