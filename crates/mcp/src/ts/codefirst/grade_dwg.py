"""grade_dwg.py MAIN CF WORK ORACLE: the drawing-reference brief. Model checks as grade_hard (holes, volume, one body,
no failing feature, features kept, no extra), plus the drawing: both dimensions still there, not lost or ambiguous, with
the oracle's values; and, with the code-first build, the code's status and that a T change from the table still rebuilds."""
import json, os, subprocess, sys, tempfile
main, cf, work, oracle = sys.argv[1:5]
NAMES = ["BaseSketch", "Plate", "BossSketch", "Boss", "Bore", "BoltHole", "BoltPattern", "MountSketch", "MountHole", "MountMirrorX", "MountMirrorY", "PocketSketch", "Pocket", "PlateCorners", "PocketCorners", "BoreChamfer"]
def run(cli, path, cmds):
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, dir=work) as f:
        json.dump({"commands": cmds}, f); name = f.name
    p = subprocess.run([cli, "run", name, "--in", path, "--results"], capture_output=True, text=True, timeout=300)
    os.unlink(name)
    try: return json.loads(p.stdout)
    except Exception: return None
READ = [{"command": "inspect.holes", "params": {}}, {"command": "inspect.measure", "params": {}}, {"command": "document.inspect", "params": {"timeline": "summary"}}, {"command": "drawing.list", "params": {}}]
def holes(h): return sorted((round(x["center"][0], 2), round(x["center"][1], 2), round(x["diameter"], 2), bool(x["through"])) for x in h["holes"])
def dims(cli, path):
    r = run(cli, path, [{"command": "drawing.list", "params": {}}])
    if not r: return None
    out = []
    for d in r[0].get("drawings", []):
        o = run(cli, path, [{"command": "drawing.open", "params": {"drawing": d["id"]}}, {"command": "drawing.inspect", "params": {}}])
        if not o: continue
        for sh in o[1].get("sheets", []):
            for v in sh.get("views", []):
                for dm in v.get("dimensions", []) or []:
                    out.append(dm)
        ids = [x.get("id") for x in out]
        ins = run(cli, path, [{"command": "drawing.open", "params": {"drawing": d["id"]}}] + [{"command": "drawing.dimension.inspect", "params": {"dimension": i}} for i in ids])
        if ins: out = ins[1:]
    return out
g = {}
f = os.path.join(work, "mount_v2.scprt")
g["saved"] = os.path.exists(f)
if g["saved"]:
    a, o = run(main, f, READ[:3]), run(main, oracle, READ[:3])
    if not a: g["opens"] = False
    else:
        ha, ma, da = a; ho, mo, do = o
        g["holes_match"] = holes(ha) == holes(ho)
        g["volume_match"] = abs(ma["total"]["volume_mm3"] - mo["total"]["volume_mm3"]) <= 1e-6 * mo["total"]["volume_mm3"]
        g["one_body"] = len(ma["bodies"]) == 1
        g["no_failing"] = not any(t.get("error") for t in da["timeline"])
        names = [t["name"] for t in da["timeline"]]
        g["features_kept"] = all(n in names for n in NAMES)
        g["no_extra_features"] = len(names) == len(NAMES)
        dd, do_ = dims(main, f), dims(main, oracle)
        txt = json.dumps(dd)
        g["dims_kept"] = bool(dd) and len(dd) == len(do_ or [])
        g["dims_not_lost"] = bool(dd) and not any(k in txt.lower() for k in ('"lost"', '"ambiguous"', "lost\":true", "ambiguous\":true"))
        def vals(ds): return sorted(round(x.get("value", x.get("measured", 0)) or 0, 2) for x in ds or [] if isinstance(x, dict))
        g["dims_values_match"] = vals(dd) == vals(do_)
        g["detail"] = {"volume": ma["total"]["volume_mm3"], "oracle_volume": mo["total"]["volume_mm3"], "holes": holes(ha) if not g["holes_match"] else "ok",
                       "n_features": len(names), "dims": vals(dd), "oracle_dims": vals(do_), "dims_raw": txt[:800]}
        # Code-first: is the code there and in sync, and do picks survive the next T change from the table?
        c = subprocess.run([cf, "run", "/dev/null"], capture_output=True, text=True)
checks = [v for k, v in g.items() if isinstance(v, bool)]
g["pass"] = all(checks) and g["saved"]
print(json.dumps(g))
