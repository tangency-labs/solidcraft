"""grade_enc.py MAINCLI CFCLI WORK ORACLE: geometry vs the oracle with the main CLI; code status with the code-first build."""
import json, os, subprocess, sys, tempfile
cli, cfcli, work, oracle = sys.argv[1:5]
NAMES = ["Block", "Hollow"] + [f"Standoff{k}" for k in range(1, 5)] + [f"Standoff{k}Pilot" for k in range(1, 5)] + [f"Vent{k}" for k in range(1, 6)]
def run(path, cmds):
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, dir=work) as f:
        json.dump({"commands": cmds}, f); name = f.name
    p = subprocess.run([cli, "run", name, "--in", path, "--results"], capture_output=True, text=True, timeout=300)
    os.unlink(name)
    try: return json.loads(p.stdout)
    except Exception: return None
READ = [{"command": "inspect.holes", "params": {}}, {"command": "inspect.measure", "params": {}}, {"command": "document.inspect", "params": {"timeline": "summary"}}]
def holes(h): return sorted((round(x["center"][0], 2), round(x["center"][1], 2), round(x["center"][2], 2), round(x["diameter"], 2)) for x in h["holes"])
g = {}
f = os.path.join(work, "enclosure_v2.scprt")
g["saved"] = os.path.exists(f)
if g["saved"]:
    a, o = run(f, READ), run(oracle, READ)
    if not a: g["opens"] = False
    else:
        ha, ma, da = a; ho, mo, do = o
        g["holes_match"] = holes(ha) == holes(ho)
        g["volume_match"] = abs(ma["total"]["volume_mm3"] - mo["total"]["volume_mm3"]) <= 1e-6 * mo["total"]["volume_mm3"]
        g["one_body"] = len(ma["bodies"]) == 1
        g["no_failing"] = not any(t.get("error") for t in da["timeline"])
        names = [t["name"] for t in da["timeline"]]
        g["features_kept"] = all(n in names for n in NAMES)
        g["feature_count"] = len(names) == len(do["timeline"])
        r = run(f, [{"command": "parameters.change", "params": {"name": "H", "expression": "40 mm"}}] + READ)
        g["still_parametric"] = bool(r) and not any(t.get("error") for t in r[-1]["timeline"])
        g["detail"] = {"volume": ma["total"]["volume_mm3"], "oracle_volume": mo["total"]["volume_mm3"], "holes": holes(ha) if not g["holes_match"] else "ok", "names": names}
        # Code status (informational except for the code-first arm): read with the code-first build.
        p = subprocess.Popen([cfcli, "mcp", "--headless", "--allow-path", work], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        def rpc(i, m, prm=None):
            p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": i, "method": m, "params": prm or {}}) + "\n"); p.stdin.flush()
            while True:
                r = json.loads(p.stdout.readline())
                if r.get("id") == i: return r
        rpc(1, "initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "g", "version": "0"}})
        rpc(2, "tools/call", {"name": "batch", "arguments": {"commands": [{"command": "open", "params": {"path": f}}]}})
        t = rpc(3, "tools/call", {"name": "model_as_code", "arguments": {}})["result"]["content"][0]["text"]
        head = t.split("\n", 1)[0]
        g["code"] = {"backed": head.startswith("// code-backed") or head.startswith("// CODE-BACKED"), "in_sync": "in sync" in head,
                     "keeps_helpers": "function standoff" in t and "function vents" in t, "keeps_loop": "for (" in t, "vents_call": [l.strip() for l in t.splitlines() if l.strip().startswith("vents(")]}
        p.stdin.close(); p.kill()
checks = [v for k, v in g.items() if isinstance(v, bool)]
g["pass"] = all(checks) and g["saved"]
print(json.dumps(g))
