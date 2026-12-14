"""cf_status.py CLI FILE [PARAM EXPR]: a saved design's code status with the code-first build: whether it is code-backed,
in sync, whether its code holds literal pick points, and (with PARAM EXPR) whether a change in the parameters table is
written back and still rebuilds with no failing feature (the picks hold)."""
import json, re, subprocess, sys
cli, path = sys.argv[1:3]
extra = sys.argv[3:5]
p = subprocess.Popen([cli, "mcp", "--headless", "--allow-path", path.rsplit("/", 1)[0]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, bufsize=1)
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
def call(tool, args):
    r = rpc("tools/call", {"name": tool, "arguments": args})["result"]
    return [b.get("text", "") for b in r.get("content", []) if b.get("type") == "text"], bool(r.get("isError"))
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "st", "version": "0"}})
rpc("notifications/initialized", notify=True)
call("batch", {"commands": [{"command": "open", "params": {"path": path}}]})
b, _ = call("model_as_code", {})
t = b[0]; head = t.split("\n", 1)[0]
out = {"code_backed": head.startswith("// code-backed") or head.startswith("// CODE-BACKED"),
       "status": "diverged" if "DIVERGED" in head else "synced" if "just written" in head else "in_sync" if "in sync" in head else "none"}
src = t.split("\n", 1)[1] if out["code_backed"] else ""
out["literal_picks"] = len(re.findall(r"(fillet|chamfer)\(\{[^\n]*edges: \[\[", src))
out["selector_picks"] = len(re.findall(r"(fillet|chamfer)\(\{[^\n]*edges: (edgesOf|select|[a-zA-Z_]+\.edges)\(", src))
if extra and out["code_backed"]:
    b, err = call("call_command", {"id": "parameters.change", "params": {"name": extra[0], "expression": extra[1]}})
    cs = next((json.loads(x[6:]) for x in b if x.startswith("code: ")), None)
    b2, _ = call("call_command", {"id": "document.inspect", "params": {"timeline": "summary"}})
    tl = json.loads(b2[0])["timeline"]
    out["after_change"] = {"status": cs and cs.get("status"), "failing": [x["name"] for x in tl if x.get("error")], "problems": (cs or {}).get("problems", [])[:3]}
print(json.dumps(out))
p.kill()
