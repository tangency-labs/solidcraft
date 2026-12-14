"""Code-backed designs spike: scripted MCP checks (round trip, GUI-style write-back, agent edits).
usage: python3 cf_demo.py CLI WORKDIR ENCLOSURE.ts MOUNT.ts"""
import json, os, re, subprocess, sys, time
cli, work, enc_path, mount_path = sys.argv[1:5]
os.makedirs(work, exist_ok=True)
ENC = open(enc_path).read(); MOUNT = open(mount_path).read()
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

# 1. Make the enclosure code-backed.
b, err = call("set_design_code", {"source": ENC})
check(not err, "enclosure code runs as the design's definition")
v0 = vol(); h0 = holes()
check(len(h0) == 4 and all(abs(h[2] - 2.5) < 1e-9 for h in h0), f"4 pilot holes of 2.5 ({h0})")
s, head = src()
check(s == ENC, "model_as_code returns the exact source, helpers and loops included")
# 2. Save, reopen: identical; and running the code again gives the same model.
f1 = os.path.join(work, "enc.scprt")
call("batch", {"commands": [{"command": "save", "params": {"path": f1}}]})
call("batch", {"commands": [{"command": "open", "params": {"path": f1}}]})
check(abs(vol() - v0) < 1e-6 and holes() == h0, "reopened: same volume and holes")
s, head = src(); check(s == ENC and "in sync" in head, "reopened: same source, in sync")
b, err = call("set_design_code", {"revert": True}, quiet=True)
check(not err and abs(vol() - v0) < 1e-6 and holes() == h0, "running the stored code again rebuilds the same model")

# 3. GUI-style edits (the engine commands the window's fields use), written back into the code.
b, err = call("call_command", {"id": "parameters.change", "params": {"name": "L", "expression": "120 mm"}})
cs = code_status(b); s, _ = src()
check(cs and cs["status"] == "synced" and 'param("L", 120)' in s, f"parameters table: L 100 -> 120 rewrites param(\"L\", 120) ({cs and cs['status']})")
check(cs and "also_changed" in cs, "the code computes standoff positions from L.value: the model is re-run from the code (also_changed listed)")
h = holes(); check(sorted(set(abs(x[0]) for x in h)) == [52.0], f"standoffs follow L through the code: |x| = 52 ({h})")
# One pilot's depth (a literal inside the helper, made 4 times): ambiguous -> diverged with options.
# The window's radius field of a post made with `diameter: 7`: the record keeps "(7 mm) / 2", which no literal holds.
b, err = call("call_command", {"id": "timeline.edit", "params": {"feature": "Standoff2", "set": {"radius": "4 mm"}}})
cs = code_status(b)
check(cs and cs["status"] == "diverged" and any("radius" in q.lower() for q in cs["problems"]), f"radius field of a post made from a diameter: diverged, explained ({cs and cs['problems']})")
call("set_design_code", {"revert": True}, quiet=True)
b, err = call("call_command", {"id": "timeline.edit", "params": {"feature": "Standoff2Pilot", "set": {"depth": "5 mm"}}})
cs = code_status(b)
check(cs and cs["status"] == "diverged" and any(o["do"] == "apply_to_all" for o in cs["options"]), f"one of four loop-made standoffs edited: diverged, with apply_to_all ({cs and cs['status']})")
s2, head = src(); check("DIVERGED" in head and s2 == s, "model_as_code says DIVERGED; the code is unchanged")
opt = next(o for o in cs["options"] if o["do"] == "apply_to_all")
print("option:", json.dumps(opt))
b, err = call("set_design_code", opt["call"]["arguments"])
s, _ = src(); check(not err and "depth: 5 " in s, "apply_to_all: the helper's literal becomes 5, every pilot hole is 5 deep")
# Edit all four pilot holes, one call at a time (as a person clicks through them).
st = []
for k in range(1, 5):
    b, err = call("call_command", {"id": "timeline.edit", "params": {"feature": f"Standoff{k}Pilot", "set": {"diameter": "2.7 mm"}}}, quiet=True)
    st.append(code_status(b)["status"])
s, _ = src()
check(st[:3] == ["diverged"] * 3 and st[3] == "synced" and "pilot = 2.7" in s, f"four pilots edited one by one: diverged x3 then synced, the helper default is 2.7 ({st})")
# The box's length field typed as a number (breaking its link to L): the call's argument becomes 130.
b, err = call("call_command", {"id": "timeline.edit", "params": {"feature": "Block", "set": {"length": "130 mm"}}})
cs = code_status(b); s, _ = src()
check(cs and cs["status"] == "synced" and "length: 130" in s and 'param("L", 120)' in s, f"Block length field 130: box({{length: 130}}), L untouched ({cs and cs['status']})")
# A feature added in the window: appended as a call.
b, err = call("call_command", {"id": "solid.fillet", "params": {"name": "OuterEdges", "edges": [[65, 35, 10], [-65, 35, 10]], "radius": "3 mm"}})
cs = code_status(b); s, _ = src()
check(cs and cs["status"] == "synced" and "OuterEdges" in s.splitlines()[-1], f"fillet added in the window is appended to the code ({cs and cs['status']})")
print(s.splitlines()[-1])
# A feature deleted in the window: diverged; detach keeps the features.
b, err = call("call_command", {"id": "timeline.delete", "params": {"feature": "Vent3"}})
cs = code_status(b)
check(cs and cs["status"] == "diverged" and any("Vent3" in p for p in cs["problems"]), "a deleted feature: diverged, named")
b, err = call("set_design_code", {"revert": True})
b2, _ = call("call_command", {"id": "document.inspect", "params": {"timeline": "summary"}}, quiet=True)
check(not err and "Vent3" in b2[0], "revert: the code runs again and Vent3 is back")

# 4. Agent edits: str-replace edits, errors point at lines and roll back.
v_before = vol()
b, err = call("set_design_code", {"edits": [{"old": "vents(5, 8);", "new": "vents(7, 8);"}, {"old": "const inset = 6;", "new": "const inset = 6 + oops;"}]})
check(err and "line" in b[0] and abs(vol() - v_before) < 1e-6, "a bad edit: error with its line, rolled back")
b, err = call("set_design_code", {"edits": [{"old": "vents(5, 8);", "new": "vents(7, 8);"}]})
b2, _ = call("call_command", {"id": "document.inspect", "params": {"timeline": "summary"}}, quiet=True)
check(not err and "Vent7" in b2[0], "vents(7, 8): seven vents")

# 5. The motor mount as code; a sketch dimension edited in the window.
b, err = call("set_design_code", {"source": MOUNT})
check(not err, "motor mount code runs")
b, _ = call("call_command", {"id": "parameters.list", "params": {}}, quiet=True)
dims = [q for q in json.loads(b[0])["parameters"] if q["source"] == "sketch" and q["expression"] in ("50 mm", "30 mm")]
print("dims:", [(q["name"], q["expression"]) for q in dims])
for q in dims:
    new = "46 mm" if q["expression"] == "50 mm" else "26 mm"
    b, err = call("call_command", {"id": "parameters.change", "params": {"name": q["name"], "expression": new}})
s, _ = src()
check('value: "46 mm"' in s and 'value: "26 mm"' in s, "MountSketch dimensions edited in the window: the sketch.dimension values in the code follow")
b, err = call("call_command", {"id": "parameters.change", "params": {"name": "n", "expression": "6"}})
cs = code_status(b); s, _ = src()
check(cs and cs["status"] == "synced" and 'param("n", 6, "none")' in s, f"n -> 6 from the parameters table ({cs and cs['status']})")
print("\nFAILED:" if fails else "\nALL PASS", fails)
