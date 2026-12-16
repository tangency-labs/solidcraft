"""SPIKE (RFC #32260, not for merge): the TypeScript model-as-code demo as an MCP session.

The harness speaks only MCP (JSON-RPC over stdio) to `solidcraft-cli mcp --headless` with the
DEFAULT tool list (no --all-tools): every step an MCP-only agent would take, no shell or files on
its side. It records each reply's bytes and wall time, checks the numbers against independent
formulas, and prints a transcript.

usage: python3 mcp_demo.py CLI WORKDIR [transcript.md]
"""
import json, math, os, subprocess, sys, time

cli, work = sys.argv[1], os.path.abspath(sys.argv[2])
out_md = sys.argv[3] if len(sys.argv) > 3 else None
os.makedirs(work, exist_ok=True)
p = subprocess.Popen([cli, "mcp", "--headless", "--param-check", "strict", "--allow-path", work],
                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, bufsize=1)
n = 0
def rpc(method, params=None, notify=False):
    global n
    msg = {"jsonrpc": "2.0", "method": method}
    if params is not None: msg["params"] = params
    if not notify:
        n += 1; msg["id"] = n
    p.stdin.write(json.dumps(msg) + "\n"); p.stdin.flush()
    if notify: return None
    while True:
        line = p.stdout.readline()
        if not line: raise SystemExit("server closed")
        r = json.loads(line)
        if r.get("id") == n: return r

t0 = time.time()
init = rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "demo", "version": "0"}})
rpc("notifications/initialized", notify=True)
tools = rpc("tools/list", {})["result"]["tools"]
startup = time.time() - t0
names = [t["name"] for t in tools]
assert "run_script" in names and "model_as_code" in names, names
rs = next(t for t in tools if t["name"] == "run_script")

rows, md, fails = [], [], []
def call(label, tool, args, show=True):
    t = time.time(); r = rpc("tools/call", {"name": tool, "arguments": args}); dt = (time.time() - t) * 1000
    res = r.get("result") or {}
    text = "".join(b.get("text", "") for b in res.get("content", []) if b.get("type") == "text")
    err = bool(res.get("isError")) or "error" in r
    code = args.get("code")
    rows.append({"step": label, "tool": tool, "code_lines": len(code.strip().splitlines()) if code else None,
                 "request_bytes": len(json.dumps(args)), "reply_bytes": len(text.encode()), "ms": round(dt, 1), "error": err})
    if show:
        md.append(f"### {label}\n\n`{tool}` ({len(text.encode())} B reply, {dt:.0f} ms{', error' if err else ''})\n")
        if code: md.append("```ts\n" + code.strip() + "\n```\n")
        elif args: md.append("```json\n" + json.dumps(args) + "\n```\n")
        md.append("Reply:\n\n```" + ("ts" if tool == "model_as_code" else "json") + "\n" + (text if len(text) < 3000 else text[:3000] + "\n... (cut here, " + str(len(text)) + " B)") + "\n```\n")
    return text, err

def check(ok, what):
    print(("PASS " if ok else "FAIL ") + what)
    md.append(("- PASS " if ok else "- **FAIL** ") + what + "\n")
    if not ok: fails.append(what)

def vol(L, t=8.0, w=60.0, d=6.0): return L * w * t - 4 * math.pi * (d / 2) ** 2 * t
def near(a, b, tol=1e-6): return abs(a - b) <= tol * max(1, abs(b))
def centers_xy(cs): return sorted((round(c[0], 6), round(c[1], 6)) for c in cs)
def corners(L, W=60.0, i=10.0): return sorted([(i, i), (L - i, i), (i, W - i), (L - i, W - i)])

READ = '({ volume: inspect.measure({}).total.volume_mm3, holes: inspect.holes({}).holes.map((h: any) => ({ c: h.center, d: h.diameter, through: h.through })) })'

# 1. Build the plate: 100 x 60 x 8, four associative through holes of 6 mm, 10 mm in from the edges.
plate = """const span = param("span", 100);
const plate = box("Plate", { length: span, width: 60, height: 8, feature: "Blank" });
const holes = plate.face("+z").inset(10).corners().drillThrough({ diameter: 6, name: "Holes", sketch: "HoleSketch" });
check(holes.count() === 4 && holes.allThrough(), "four through holes");
check(plate.measure().closed, "closed plate");
({ centers: holes.centers(), volume: plate.measure().volume_mm3 })"""
text, err = call("1. Build the plate (run_script)", "run_script", {"code": plate})
r = json.loads(text)
check(not err and r["ok"], "plate built in one run_script call")
check(near(r["value"]["volume"], vol(100)), f"volume {r['value']['volume']:.6f} = 100*60*8 - 4*pi*9*8 = {vol(100):.6f}")
check(centers_xy(r["value"]["centers"]) == corners(100), f"hole centres {centers_xy(r['value']['centers'])}")

# 2. Read it back as code, and against the JSON reads an agent has today.
as_code, err = call("2. Read the model as code (model_as_code)", "model_as_code", {})
check(not err and "drillThrough" in as_code, "model_as_code names the verbs")
doc_json, _ = call("2b. The same design as inspect_design {} (JSON, for size)", "inspect_design", {}, show=False)
exp_json, _ = call("2c. The same design as timeline.export_script (JSON, for size)", "call_command", {"id": "timeline.export_script", "params": {}}, show=False)
md.append(f"For size: `inspect_design {{}}` replied {len(doc_json.encode())} B and `call_command timeline.export_script` {len(exp_json.encode())} B; `model_as_code` {len(as_code.encode())} B.\n")

# 3. A mistake: a mass where a length goes, inside a helper. The error lands on the script's line and the design rolls back.
bad = """const lug = box("Lug", { length: 20, width: 20, height: 5, corner: [0, 0, 20] });
lug.face("+z").inset(5).corners().drillThrough({ diameter: "2 kg", name: "LugHoles" });
inspect.measure({}).bodies.length"""
text, err = call("3. A failing script rolls back (run_script)", "run_script", {"code": bad})
r = json.loads(text)
check(err and r["error"].get("line") == 2, f"error at the script's line 2, column {r['error'].get('column')}: {r['error'].get('message')}")
check(r.get("rolled_back") is True, "rolled back")
text, _ = call("3b. Nothing of it stayed (run_script)", "run_script", {"code": "({ features: document.inspect({ timeline: \"summary\" }).timeline.map((f: any) => f.name), bodies: inspect.measure({}).bodies.length, holes: inspect.holes({}).holes.length })"})
r = json.loads(text)
check(r["value"]["features"] == ["Blank", "HoleSketch", "Holes"] and r["value"]["bodies"] == 1 and r["value"]["holes"] == 4, f"timeline still {r['value']['features']}, 1 body (the Lug box from line 1 went too)")

# 4. Change the length to 120 through run_script: the holes follow and stay through.
edit = """parameters.change({ name: "span", expression: "120 mm" });
const h = inspect.holes({}).holes;
check(h.length === 4 && h.every((x: any) => x.through), "four through holes after the edit");
({ centers: h.map((x: any) => x.center), volume: inspect.measure({}).total.volume_mm3 })"""
text, err = call("4. Change span to 120 (run_script)", "run_script", {"code": edit})
r = json.loads(text)
check(not err and centers_xy(r["value"]["centers"]) == corners(120), f"holes follow: {centers_xy(r['value']['centers'])}")
check(near(r["value"]["volume"], vol(120)), f"volume {r['value']['volume']:.6f} = {vol(120):.6f} (delta {r['value']['volume'] - vol(100):.6f} = 20*60*8)")

# 4b. The Blank's own fields (what the property editor writes): length 130, height 12. The holes still follow and stay through.
prop = """timeline.edit({ feature: "Blank", set: { length: "130 mm", height: "12 mm" } });
const h = inspect.holes({}).holes;
({ centers: h.map((x: any) => x.center), through: h.every((x: any) => x.through), volume: inspect.measure({}).total.volume_mm3 })"""
text, err = call("4b. Edit the Blank's fields: length 130, height 12, then back (run_script)", "run_script", {"code": prop})
r = json.loads(text)
check(not err and centers_xy(r["value"]["centers"]) == corners(130) and r["value"]["through"], f"holes follow the feature's own fields: {centers_xy(r['value']['centers'])}, through")
check(near(r["value"]["volume"], vol(130, t=12)), f"volume {r['value']['volume']:.6f} = {vol(130, t=12):.6f}")
call("4c. Back to span (run_script)", "run_script", {"code": 'timeline.edit({ feature: "Blank", set: { length: "span", height: "8 mm" } }); inspect.measure({}).total.volume_mm3'}, show=False)

# 5. Save, open again, check, edit again.
path = os.path.join(work, "plate120.scprt")
if os.path.exists(path): os.remove(path)
call("5. Save", "batch", {"commands": [{"command": "save", "params": {"path": path}}]}, show=False)
check(os.path.exists(path), f"saved {os.path.basename(path)}")
call("5b. Open it", "batch", {"commands": [{"command": "open", "params": {"path": path}}]}, show=False)
text, err = call("5c. Reopened: read, then span 140 (run_script)", "run_script", {"code": "const before = " + READ + ';\nparameters.change({ name: "span", expression: "140 mm" });\n({ before, after: ' + READ + " })"})
r = json.loads(text)["value"]; r["holes"] = r["after"]["holes"]
check(centers_xy([h["c"] for h in r["before"]["holes"]]) == corners(120) and near(r["before"]["volume"], vol(120)), "reopened file has the 120 plate")
check(centers_xy([h["c"] for h in r["holes"]]) == corners(140) and all(h["through"] for h in r["holes"]), "reopened file still follows: span 140 moves the holes")
call("5d. Back to 120", "call_command", {"id": "parameters.change", "params": {"name": "span", "expression": "120 mm"}}, show=False)
code120, _ = call("5e. model_as_code of the 120 plate", "model_as_code", {}, show=False)

# 6. Feed model_as_code into a fresh design: same volume, same hole centres, and it reads back as the same code.
call("6. New design", "batch", {"commands": [{"command": "new_design", "params": {}}]}, show=False)
text, _ = call("6a. Fresh design is empty", "run_script", {"code": "inspect.measure({}).bodies.length"}, show=False)
check(json.loads(text)["value"] == 0, "fresh design has no bodies")
text, err = call("6b. Rebuild from model_as_code (run_script)", "run_script", {"code": code120 + READ})
r = json.loads(text)
check(not err, "model_as_code output runs as a script")
if not err:
    v = r["value"]
    check(near(v["volume"], vol(120)), f"rebuilt volume {v['volume']:.6f} = {vol(120):.6f}")
    check(centers_xy([h["c"] for h in v["holes"]]) == corners(120) and all(h["through"] and h["d"] == 6 for h in v["holes"]), "rebuilt hole centres and diameters match")
again, _ = call("6c. model_as_code of the rebuilt design", "model_as_code", {}, show=False)
strip = lambda s: "\n".join(s.splitlines()[1:])
check(strip(again) == strip(code120), "the rebuilt design reads back as the same code (a fixed point)")
text, _ = call("6d. Rebuilt design still follows span (run_script)", "run_script", {"code": 'parameters.change({ name: "span", expression: "90 mm" });\n' + READ})
v = json.loads(text)["value"]
check(centers_xy([h["c"] for h in v["holes"]]) == corners(90) and near(v["volume"], vol(90)), "rebuilt design follows span 90")

# 7. The bracket (counterbored M6, offset-sketch rim, mirror, fillets), as a fresh agent wrote it with raw commands.
BRACKET = 'const out: any = {};\n\nparam("width", 80); param("depth", 50); param("thick", 10); param("inset", 12); param("rim", 4);\ncmd("sketch.create", {plane: "XY", name: "BaseSketch"});\ncmd("sketch.draw.dimensioned", {command: "sketch.rectangle.center", params: {center: [0,0], corner: [40,25]}, dimensions: {width: "width", height: "depth"}});\nout.baseSolve = cmd("sketch.solve", {});\ncmd("sketch.finish", {});\ncmd("solid.extrude", {distance: "thick", name: "Base", body_name: "Bracket"});\ncmd("sketch.create", {plane: "XY", offset: "thick", name: "RimSketch"});\nconst r = cmd("sketch.draw.dimensioned", {command: "sketch.rectangle.center", params: {center: [0,0], corner: [40,25]}, dimensions: {width: "width", height: "depth"}});\nout.rimRect = r.created;\nconst off = cmd("sketch.offset", {curves: r.created.curves.slice(0,4), distance: "rim", side: [0,0]});\nout.offset = off.created;\nout.rimSolve = cmd("sketch.solve", {});\ncmd("sketch.finish", {});\nout.rim = cmd("solid.extrude", {distance: 3, operation: "join", profiles: [{point: [38, 0]}], name: "Rim"});\nout.vol1 = body("Bracket").measure().volume_mm3;\n\n\ncmd("sketch.create", {plane: "XY", offset: "thick", name: "HolePts"});\nconst a = cmd("sketch.point", {point: [28, 13]});\nconst b = cmd("sketch.point", {point: [28, -13]});\nconst p1 = a.created.points[0], p2 = b.created.points[0];\ncmd("sketch.dimension", {entities: ["origin", p1], type: "horizontal", value: "width/2 - inset"});\ncmd("sketch.dimension", {entities: ["origin", p1], type: "vertical", value: "depth/2 - inset"});\ncmd("sketch.dimension", {entities: ["origin", p2], type: "horizontal", value: "width/2 - inset"});\ncmd("sketch.dimension", {entities: ["origin", p2], type: "vertical", value: "depth/2 - inset"});\nout.solve = cmd("sketch.solve", {});\ncmd("sketch.finish", {});\nout.hole = cmd("solid.hole", {sketch: "HolePts", type: "counterbore", clearance: "M6", head: "ISO 4762", name: "CBHoles"});\nout.mirror = cmd("solid.mirror", {features: ["CBHoles"], plane: "YZ", name: "MirrorHoles"});\nout.vol2 = body("Bracket").measure().volume_mm3;\nout.faces2 = body("Bracket").measure().faces;\n\n\nout.f = cmd("solid.fillet", {edges: [[40,25,5],[-40,25,5],[40,-25,5],[-40,-25,5]], radius: 6, name: "CornerFillets"});\nconst m = body("Bracket").measure();\nout.vol = m.volume_mm3; out.faces = m.faces; out.bbox = m.bbox;\nout.expect13 = 39978.17016198534 - 4*36*(1-Math.PI/4)*13;\nout.expect10 = 39978.17016198534 - 4*36*(1-Math.PI/4)*10;\n\ninspect.measure({}).total.volume_mm3'
BREAD = '({ v: inspect.measure({}).total.volume_mm3, holes: inspect.holes({}).holes.map((h: any) => h.center), failing: document.inspect({ timeline: "summary" }).timeline.filter((f: any) => f.error).length })'
call("7. New design", "batch", {"commands": [{"command": "new_design", "params": {}}]}, show=False)
text, err = call("7a. Build the bracket with raw commands (run_script)", "run_script", {"code": BRACKET}, show=False)
v0 = json.loads(text)["value"]
check(not err and near(v0, 39576.435524, 1e-9), f"bracket built, volume {v0:.6f}")
bcode, err = call("7b. Read the bracket as code (model_as_code)", "model_as_code", {})
check(not err and "feature(" not in bcode and "width/2 - inset" in bcode, "bracket reads as verbs and commands with its expressions, no raw records")
call("7c. New design", "batch", {"commands": [{"command": "new_design", "params": {}}]}, show=False)
text, err = call("7d. Rebuild the bracket from model_as_code (run_script)", "run_script", {"code": bcode + BREAD}, show=False)
v = json.loads(text).get("value") or {}
check(not err and near(v.get("v", 0), v0) and sorted(map(tuple, v["holes"])) == sorted([(x, y, 10.0) for x in (-28.0, 28.0) for y in (-13.0, 13.0)]) and v["failing"] == 0, f"rebuilt bracket: same volume and hole centres, no failing features")
again, _ = call("7e. model_as_code of the rebuilt bracket", "model_as_code", {}, show=False)
check(strip(again) == strip(bcode), "the rebuilt bracket reads back as the same code")
text, err = call("7f. width 110 on the rebuilt bracket (run_script)", "run_script", {"code": 'parameters.change({ name: "width", expression: "110 mm" });\n' + BREAD}, show=False)
v = json.loads(text)["value"]
check(near(v["v"] - v0, 15720.0, 1e-9) and sorted(abs(h[0]) for h in v["holes"]) == [43.0] * 4, f"rebuilt bracket follows width: dV {v['v'] - v0:.6f} = 30*(50*10 + 2*4*3), holes at X +-43")

# 8. A raw record that would fail (a sketch dimension whose model parameter is missing) fails loudly and rolls back.
rec = next(l for l in bcode.splitlines() if l.startswith('sketch("HolePts"'))
loud = 'feature({ name: "Broken", type: "sketch", plane: { name: "XY", type: "origin" }, sketch: { points: [{ fixed: true, id: "origin", pos: [0, 0] }, { fixed: false, id: "p1", pos: [5, 5] }], curves: [], constraints: [{ id: "k1", type: "distance_x", p: 0, q: 1, param: "d999", value: 5 }], counters: { p: 1, k: 1 } } });'
text, err = call("8. A raw record that fails is an error, not a silent ok (run_script)", "run_script", {"code": loud})
r = json.loads(text)
check(err and r.get("rolled_back") is True, f"loud: {r.get('error', {}).get('message')}")

wall = time.time() - t0
p.stdin.close(); p.wait(timeout=30)

table = ["| Step | Tool | Code lines | Request B | Reply B | ms |", "|---|---|---|---|---|---|"]
for row in rows:
    table.append(f"| {row['step']} | `{row['tool']}` | {row['code_lines'] or ''} | {row['request_bytes']} | {row['reply_bytes']} | {row['ms']} |")
summary = (f"Startup + initialize + tools/list: {startup:.2f} s; tools/list {len(json.dumps(tools))} B ({len(tools)} tools); run_script's description {len(rs['description'])} B.\n"
           f"Whole session wall time: {wall:.2f} s. Checks: {'ALL PASS' if not fails else 'FAILED: ' + '; '.join(fails)}\n")
print("\n".join(table)); print(summary)
json.dump({"rows": rows, "startup_s": startup, "wall_s": wall, "fails": fails, "as_code": as_code}, open(os.path.join(work, "demo.json"), "w"), indent=1)
if out_md:
    open(out_md, "w").write("## Transcript\n\n" + "\n".join(md) + "\n## Numbers\n\n" + "\n".join(table) + "\n\n" + summary)
sys.exit(1 if fails else 0)
