"""make_start2.py CLI DIR: round-2 start files. mount2.scprt (the mount with selector picks, code-backed), dwg.scprt (the same
with a drawing MountDwg: a top view and two length dimensions on the plate's outline), dwg_oracle.scprt (the brief's
edits made in the code, same drawing)."""
import json, subprocess, sys
cli, D = sys.argv[1:3]
def session():
    p = subprocess.Popen([cli, "mcp", "--headless", "--allow-path", D], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    n = [0]
    def call(tool, args):
        n[0] += 1
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n[0], "method": "tools/call" if tool else "initialize", "params": {"name": tool, "arguments": args} if tool else {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "m", "version": "0"}}}) + "\n"); p.stdin.flush()
        while True:
            r = json.loads(p.stdout.readline())
            if r.get("id") == n[0]:
                return [b.get("text", "") for b in (r.get("result") or {}).get("content", [])], (r.get("result") or {}).get("isError")
    call(None, None); return call
def cc(c, cid, params):
    b, err = c("call_command", {"id": cid, "params": params})
    if err: print("ERR", cid, b[0][:400])
    return json.loads(b[0]) if not err else None
M2 = open(f"{D}/mount2.ts").read()
ORACLE = (M2.replace('param("L", 120)', 'param("L", 140)').replace('param("W", 80)', 'param("W", 90)').replace('param("T", 8)', 'param("T", 10)')
          .replace('param("boss_h", 15)', 'param("boss_h", 13)').replace('param("pcd", 50)', 'param("pcd", 52)').replace('param("n", 4, "none")', 'param("n", 6, "none")')
          .replace('value: "50 mm"', 'value: "60 mm"').replace('value: "30 mm"', 'value: "35 mm"'))
for src, out, dwg in [(M2, "mount2.scprt", False), (M2, "dwg.scprt", True), (ORACLE, "dwg_oracle.scprt", True)]:
    c = session()
    b, err = c("set_design_code", {"source": src}); print(out, "code:", b[0][:200].replace("\n", " "), err)
    if dwg:
        T = 10 if src is ORACLE else 8; L = 140 if src is ORACLE else 120; W = 90 if src is ORACLE else 80
        d = cc(c, "drawing.create", {"name": "MountDwg", "reply": "short"})
        v = cc(c, "drawing.view.base", {"sheet": d["sheets"][0]["name"], "view": "top", "scale": "1:2", "position_mm": [150, 150]})
        a = cc(c, "drawing.dimension.add", {"view": v["view"], "kind": {"length": {"edge": [0, -W / 2, T]}}})
        b2 = cc(c, "drawing.dimension.add", {"view": v["view"], "kind": {"length": {"edge": [L / 2, 0, T]}}})
        for x in (a, b2):
            print("  dim", json.dumps(cc(c, "drawing.dimension.inspect", {"dimension": x["dimension"]}))[:500])
        cc(c, "drawing.close", {})
    b, err = c("batch", {"commands": [{"command": "save", "params": {"path": f"{D}/{out}"}}, {"command": "inspect.measure", "params": {}}]})
    print(out, b[0][:300].replace("\n", " "))
