"""Code-backed designs spike: scripted MCP checks (round trip, GUI-style write-back, agent edits).
usage: python3 cf2_demo.py CLI WORKDIR ENCLOSURE.ts MOUNT.ts MOUNT2.ts (round 2: selectors, stable ids, inverse maps, coupled literals)"""
import json, os, re, subprocess, sys, time
cli, work, enc_path, mount_path, mount2_path = sys.argv[1:6]
os.makedirs(work, exist_ok=True)
ENC = open(enc_path).read(); MOUNT = open(mount_path).read(); MOUNT2 = open(mount2_path).read()
p = subprocess.Popen([cli, "mcp", "--headless", "--allow-path", work], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, bufsize=1)
n = 0
def rpc(method, params=None, notify=False):
    global n
    msg = {"jsonrpc": "2.0", "method": method}
    if params is not None: msg["params"] = params
    if not notify: n += 1; msg["id"] = n
    p.stdin.write(json.dumps(msg) + "\n"); p.stdin.flush()
    if notify: return None
    while True:
        r = json.loads(p.stdout.readline())
        if r.get("id") == n: return r
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "cf", "version": "0"}})
rpc("notifications/initialized", notify=True)
fails = []
def call(tool, args, quiet=False):
    t = time.time(); r = rpc("tools/call", {"name": tool, "arguments": args}); dt = (time.time() - t) * 1000
    res = r.get("result") or {}
    blocks = [b.get("text", "") for b in res.get("content", []) if b.get("type") == "text"]
    if not quiet: print(f"--- {tool} {json.dumps(args)[:160]} ({dt:.0f} ms){' ERROR' if res.get('isError') else ''}\n" + "\n".join(b[:1800] for b in blocks))
    return blocks, bool(res.get("isError"))
def code_status(blocks):
    for b in blocks:
        if b.startswith("code: "): return json.loads(b[6:])
    return None
def check(ok, what):
    print(("PASS " if ok else "FAIL ") + what)
    if not ok: fails.append(what)
def measure():
    b, _ = call("batch", {"commands": [{"command": "inspect.measure", "params": {}}, {"command": "inspect.holes", "params": {}}]}, quiet=True)
    r = json.loads(b[0])
    res = r.get("results") or r.get("steps") or r
    return r
def src():
    b, _ = call("model_as_code", {}, quiet=True)
    t = b[0]
    return t.split("\n", 1)[1] if t.startswith("// code-backed design") or t.startswith("// CODE-BACKED") else t, t.split("\n", 1)[0]
def vol():
    b, _ = call("call_command", {"id": "inspect.measure", "params": {}}, quiet=True)
    return json.loads(b[0])["total"]["volume_mm3"]
def holes():
    b, _ = call("call_command", {"id": "inspect.holes", "params": {}}, quiet=True)
    return sorted((round(h["center"][0], 3), round(h["center"][1], 3), round(h["diameter"], 3)) for h in json.loads(b[0])["holes"])


def J(b): return json.loads(b[0])
def cc(cid, params, quiet=True):
    b, err = call("call_command", {"id": cid, "params": params}, quiet=quiet)
    return b, err
def timeline():
    b, _ = cc("document.inspect", {"timeline": "summary"})
    return {t["name"]: t for t in J(b)["timeline"]}
def ids(): return {n: t["id"] for n, t in timeline().items()}
def failing(): return [n for n, t in timeline().items() if t.get("error")]
def facenames(body="MotorMount"):
    b, _ = cc("model.faces", {"body": body})
    return sorted(f["name"] for f in J(b)["faces"])

# A. The motor mount with selectors runs and is the same model as the one with points.
b, err = call("set_design_code", {"source": MOUNT2})
check(not err, "mount with selectors (edgesOf) runs as the design's code")
v = vol(); check(abs(v - 78088.62135401851) < 1e-6, f"same volume as the mount with literal picks ({v})")
i0 = ids(); f0 = facenames()
# B. A code edit reruns the code: every feature keeps its id, every face its persistent name.
b, err = call("set_design_code", {"edits": [{"old": 'param("boss_h", 15)', "new": 'param("boss_h", 18)'}]})
i1 = ids(); f1 = facenames()
check(not err and i1 == i0, f"code edit + rerun: every feature keeps its id ({sum(i0[k] == i1.get(k) for k in i0)}/{len(i0)})")
check(f1 == f0, f"code edit + rerun: every face keeps its persistent name ({len(set(f0) & set(f1))}/{len(f0)} kept)")
# C. T 8 -> 10 by code: the picks are selectors, nothing misses.
b, err = call("set_design_code", {"edits": [{"old": 'param("T", 8)', "new": 'param("T", 10)'}]})
check(not err and not failing() and ids() == i0, f"T 8 -> 10 in code: runs, no failing feature, ids kept ({b[0][:200] if err else ''})")
# ... and T 10 -> 12 from the parameters table (the window): written back, the code's rerun matches.
b, err = cc("parameters.change", {"name": "T", "expression": "12 mm"})
cs = code_status(b); s, head = src()
check(cs and cs["status"] == "synced" and 'param("T", 12)' in s and not failing(), f"T -> 12 in the parameters table: synced, code says 12, nothing fails ({cs})")
# D. A drawing dimension on an edge survives code edits and reruns.
b, err = cc("drawing.create", {"name": "MountDwg", "reply": "short"}, quiet=False)
dwg = J(b) if not err else {}
b, err = cc("drawing.view.base", {"sheet": dwg.get("sheets", [{}])[0].get("name", "Sheet 1"), "view": "top", "scale": "1:2", "position_mm": [150, 150]}, quiet=False)
view = J(b).get("view") if not err else None
b, err = cc("drawing.dimension.add", {"view": view, "kind": {"length": {"edge": [0, -40, 12]}}}, quiet=False)
dim = J(b).get("dimension") if not err else None
def dimread():
    cc("drawing.open", {"drawing": dwg.get("id")})
    b, err = cc("drawing.dimension.inspect", {"dimension": dim})
    return (J(b) if not err else {"error": b[0][:300]})
d0 = dimread(); print("dim:", json.dumps(d0)[:600])
cc("drawing.close", {}, quiet=False)
b, err = call("set_design_code", {"edits": [{"old": 'param("L", 120)', "new": 'param("L", 140)'}]})
d1 = dimread(); print("dim after L 140 by code:", json.dumps(d1)[:600])
cc("drawing.close", {})
b, err = cc("parameters.change", {"name": "L", "expression": "150 mm"})
d2 = dimread(); print("dim after L 150 in the window:", json.dumps(d2)[:600])
cc("drawing.close", {})
def dlost(d): return "error" in d or any(k in json.dumps(d).lower() for k in ('"lost"', '"ambiguous"', '"status": "lost', 'lost": true'))
def dval(d):
    t = d.get("measured_text"); return float(t) if t else None
check(dim is not None and not dlost(d0) and not dlost(d1) and not dlost(d2) and [dval(d0), dval(d1), dval(d2)] == [104.0, 124.0, 134.0],
      f"a drawing dimension on the plate's edge survives a code rerun and a window edit, reading the new lengths (104 -> 124 -> 134: {dval(d0)}, {dval(d1)}, {dval(d2)})")
# E. A fillet added in the window is appended as a selector, not points.
b, err = cc("solid.fillet", {"name": "BossBase", "edges": [[15, 0, 12]], "radius": "2 mm"})
cs = code_status(b); s, _ = src(); last = s.rstrip().splitlines()[-1]
check(cs and cs["status"] == "synced" and "BossBase" in last and ("edgesOf(" in last or "select(" in last), f"window fillet appended with a selector: {last}")
i2 = ids()
b, err = call("set_design_code", {"edits": [{"old": 'param("W", 80)', "new": 'param("W", 84)'}]})
check(not err and ids() == i2 and not failing(), "rerun after the append: the appended fillet keeps its id too")
# F. Readback of literal picks as selectors (a plain design: the round-1 mount, detached).
call("set_design_code", {"source": MOUNT}, quiet=True); call("set_design_code", {"detach": True}, quiet=True)
b, _ = call("model_as_code", {}, quiet=True); rb = b[0]
fl = [l for l in rb.splitlines() if "solid.fillet" in l or "solid.chamfer" in l]
print("\n".join(fl))
check(len(fl) == 3 and all("edgesOf(" in l or "select(" in l for l in fl), "model_as_code reads the three fillet/chamfer picks back as selectors")
b, err = call("set_design_code", {"source": rb})
check(not err and abs(vol() - 78088.62135401851) < 1e-6, "the readback runs as code and rebuilds the same volume")

# G. Enclosure: cylinder({diameter}) maps back through the radius; coupled literals.
b, err = call("set_design_code", {"source": ENC})
ie = ids()
b, err = cc("timeline.edit", {"feature": "Standoff2", "set": {"radius": "4 mm"}})
cs = code_status(b)
opt = [o for o in (cs or {}).get("options", []) if o["do"] == "apply_to_all"]
check(cs and cs["status"] == "diverged" and opt and "diameter: 8" in json.dumps(opt[0]["call"]), f"one post's radius 3.5 -> 4: diverged, apply_to_all writes diameter: 8 ({opt[:1]})")
st = []
for k in (1, 3, 4):
    b, err = cc("timeline.edit", {"feature": f"Standoff{k}", "set": {"radius": "4 mm"}})
    st.append(code_status(b)["status"])
s, _ = src()
check(st[-1] == "synced" and "diameter: 8" in s, f"all four radii 4: synced through the inverse map, diameter: 8 ({st})")
call("set_design_code", {"revert": True}, quiet=True)
b, err = cc("timeline.edit", {"feature": "Standoff2", "set": {"height": "10 mm"}})
cs = code_status(b)
opts = {o["do"]: o for o in (cs or {}).get("options", [])}
print(json.dumps({k: {"what": o.get("what"), "tried": o.get("tried")} for k, o in opts.items() if k.startswith("apply")}, indent=1)[:1500])
check("apply_to_all" in opts and "apply_to_all_with_coupled" in opts and "wall + 10 mm" in json.dumps(opts["apply_to_all_with_coupled"]["call"]), "post height: apply_to_all also offered with the coupled hole start (wall + 8 mm -> wall + 10 mm)")
check(opts.get("apply_to_all", {}).get("tried", {}).get("runs") is False and opts.get("apply_to_all_with_coupled", {}).get("tried", {}).get("runs") is True,
      "each option was tried: the literal alone leaves the pilots failing (named), with the coupled start it runs")
b, err = call("set_design_code", opts["apply_to_all_with_coupled"]["call"]["arguments"])
check(not err and not failing(), "apply_to_all_with_coupled applied: posts 10 tall, pilots start on their tops")
# H. Vents 5 -> 7 by code: the existing features keep their ids; the two new vents get new ones.
call("set_design_code", {"source": ENC}, quiet=True); ie = ids()
b, err = call("set_design_code", {"edits": [{"old": "vents(5, 8);", "new": "vents(7, 8);"}]})
ie2 = ids()
check(not err and all(ie2.get(k) == v for k, v in ie.items()) and "Vent7" in ie2 and ie2["Vent7"] not in ie.values(), f"vents(7, 8): the 5 vents and the rest keep their ids, Vent6/Vent7 are new ({[(k, ie.get(k), ie2[k]) for k in ie2 if k.startswith('Vent')]})")

# I. Restructuring the code (the corners forEach written as a for loop): site keys change, the names don't: ids kept by name.
call("set_design_code", {"source": ENC}, quiet=True); ia = ids()
b, err = call("set_design_code", {"edits": [{"old": "corners.forEach(([i, j], k) => standoff(`Standoff${k + 1}`, i * sx, j * sy));",
                                            "new": "for (let k = 0; k < 4; k++) { const [i, j] = corners[k]; standoff(`Standoff${k + 1}`, i * sx, j * sy); }"}]})
ib = ids()
check(not err and ib == ia, f"a loop rewritten (forEach -> for): every feature keeps its id, by name ({sum(ia[k] == ib.get(k) for k in ia)}/{len(ia)})")
# J. A parameter made in the window that an earlier one then uses: the rerun still clears the design (dependency order).
cc("parameters.add", {"name": "top_z", "expression": "45 mm"})
cc("parameters.change", {"name": "H", "expression": "top_z - 10 mm"})
b, err = call("set_design_code", {"revert": True})
check(not err and not failing(), f"revert with H = top_z - 10 (an earlier parameter using a later one): the design clears and reruns ({b[0][:160] if err else ''})")
# K. A dry run of a parameter change on a code-backed design says the code would rerun.
b, err = call("batch", {"commands": [{"command": "set_parameter", "params": {"name": "L", "expression": "140 mm"}}], "dry_run": True})
check(any("dry run shows the window's change alone" in x for x in b), "dry run on a code-backed design: says a real change reruns the code")
print("\nFAILED:" if fails else "\nALL PASS", fails)
