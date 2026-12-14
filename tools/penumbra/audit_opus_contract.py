"""Audit original Opus layout and saved feature intent before a native render."""
from pathlib import Path
import argparse
import json
import hashlib
from collections import Counter

def pin(x):return json.dumps(x,sort_keys=True,separators=(",",":"))
def digest(x):return hashlib.sha256(Path(x).read_bytes()).hexdigest()

def overlaps(a,b,epsilon=.001):
    return not any(x-y>epsilon or u-v>epsilon for x,y,u,v in zip(a["min"],b["max"],b["min"],a["max"]))

def audit(scene_path,shot_path,require_full=False):
    inventory=json.loads(scene_path.read_bytes())
    shot=json.loads(shot_path.read_bytes())["setup"]
    bodies=inventory["bodies"]
    ids=[pin(x["stable_target"]) for x in bodies]
    if len(set(ids))!=len(ids) or any(row["ordinal"]!=i for i,row in enumerate(bodies)):
        raise ValueError("ambiguous or reordered inventory")
    by_id=dict(zip(ids,bodies))
    mapped={}
    for role in ("surfaces","coats","optics"):
        group=shot.get(role,[])
        keys=[pin(x["target"]) for x in group]
        if len(set(keys))!=len(keys) or any(k not in by_id for k in keys):
            raise ValueError(f"{role}: duplicate or missing target")
        mapped[role]=dict(zip(keys,group))
    if require_full:
        if len(bodies)!=511 or any(len(mapped[k])!=n for k,n in [("surfaces",104),("coats",6),("optics",30)]):
            raise ValueError("input is not the complete authored Opus IV inventory")
    opt=mapped["optics"]
    candidates=[(a,b) for i,a in enumerate(opt) for b in list(opt)[i+1:] if overlaps(by_id[a]["bounds"],by_id[b]["bounds"])]
    seen_opaque=[(a,b) for a in opt for b in ids if b not in opt and overlaps(by_id[a]["bounds"],by_id[b]["bounds"])]
    sizes=[by_id[k]["triangles"] for k in opt]
    textures=set()
    for x in mapped["surfaces"].values():
        s=x.get("source",{})
        for k,val in s.items():
            if k.endswith("_sha256") and isinstance(val,str):textures.add((k,val))
    opts=shot["job"]["options"]
    lighting=opts.get("lighting") or {}
    diagnostics={
        "body_count":len(bodies),"triangles":sum(r["triangles"] for r in bodies),
        "texture_assignments":len(mapped["surfaces"]),"unique_catalog_role_digests":len(textures),
        "clearcoats":len(mapped["coats"]),"optical_bodies":len(opt),
        "optics_by_boundary":dict(Counter(x["optics"]["boundary"] for x in opt.values())),
        "optical_triangle_total":sum(sizes),"optical_maximum_triangles":max(sizes,default=0),
        "optical_over_5120_triangles":sum(n>5120 for n in sizes),
        "transparent_shadow_requests":sum(x["optics"].get("shadow_transmission",False) for x in opt.values()),
        "optical_optical_aabb_candidates":len(candidates),
        "optical_other_aabb_candidates":len(seen_opaque),
        "area_lights":len(lighting.get("area_lights",[])),
        "point_lights":sum(x.get("cone") is None for x in lighting.get("punctual_lights",[])),
        "spot_lights":sum(x.get("cone") is not None for x in lighting.get("punctual_lights",[])),
        "aging_layers":sum(x.get("enabled",True) for x in opts.get("aging",[])),
        "saved_output":{"width":shot["width"],"height":shot["height"],"samples":opts["samples"],
                        "depth":opts["max_depth"],"tone_map":opts.get("tone_map")},
        "geometric_limit":"AABB candidates are not triangle intersections or nested-medium certificates.",
        "target_preserved":"Audited inventory and saved binding identities; no simplification, substitutions, or rendering.",
        "inventory_sha256":digest(scene_path),"setup_sha256":digest(shot_path)
    }
    return diagnostics

if __name__=="__main__":
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("inventory",type=Path)
    cli.add_argument("setup",type=Path)
    cli.add_argument("--full-opus",action="store_true")
    a=cli.parse_args()
    print(json.dumps(audit(a.inventory,a.setup,a.full_opus),indent=2))
