#!/usr/bin/env python3
"""Run the same parts on two builds of solidcraft-cli and report where the second one is worse (#42580).

Usage: compare.py --old CLI --new CLI --out DIR [--jobs N] [--timeout S] [--names OLD NEW] CASES...

CASES are folders of cases in the format of tests/kernel-cases (recipe.json, expected.json), or
folders above such; parts.py writes the everyday parts. Each case runs in a process of its own, so a
crash or a hang costs that case only, with "Certify geometry" off, as the app builds a new design.

Worse, as https://github.com/tangency-labs/solidcraft/issues/42580#issuecomment-8189219439 says:
- wrong shape: built without a message, but its volume, area, size or place is off, or it isn't closed;
- refused: a message, a crash or a time-out where the old build makes it right;
- slower: more than twice the time and at least 0.25 s more, the fastest of three runs on each.
A different number of faces, edges or points, or another kind of surface, is not a fault.

Writes DIR/results.jsonl (one line a case) and DIR/report.md. Exit 1 when something is worse.
"""
import argparse
import collections
import json
import os
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

SLOWER, SLOWER_S, RERUNS = 2.0, 0.25, 2
# How a shape is cut into faces, not what it is.
COUNTS = {"faces", "edges", "vertices", "surface_types", "splines", "boundary_edges"}
RIGHT, WRONG, REFUSED, CRASHED, LATE, NOT_RUN = "right", "wrong", "refused", "crashed", "timed out", "not run"


def cases_in(folders):
    found = []
    for f in map(Path, folders):
        found += [f] if (f / "recipe.json").is_file() else sorted(p.parent for p in f.rglob("recipe.json"))
    return [c for c in found if (c / "expected.json").is_file()]


def verdict(r):
    """One graded case as (verdict, why)."""
    status, error = r.get("status"), r.get("error")
    if status == "crash":
        return CRASHED, error or ""
    bad = [c for c in r.get("checks") or [] if not c.get("ok") and c.get("check") not in COUNTS]
    if bad:
        return WRONG, "; ".join(f"{c.get('check')} {short(c.get('got'))} for {short(c.get('want'))}" for c in bad[:4])
    if status == "pass" or r.get("checks") is not None:
        return RIGHT, ""
    if error and error.startswith(("recipe.json", "expected.json")):
        return NOT_RUN, error
    if error and error.startswith("succeeded where"):
        return WRONG, error
    return REFUSED, error or "no reason given"


def short(v):
    if isinstance(v, float):
        return f"{v:.6g}"
    if isinstance(v, list):
        return "[" + ", ".join(short(x) for x in v) + "]"
    return str(v)[:160]


def run(cli, case, timeout):
    """One case on one build, with an environment and settings of its own: nothing of the user's."""
    start = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="kernel-compare-") as home:
        env = {"PATH": os.environ.get("PATH", ""), "HOME": home, "TMPDIR": home, "SOLIDCRAFT_SETTINGS_DIR": home}
        return run_in(cli, case, timeout, start, env)


def run_in(cli, case, timeout, start, env):
    command = [str(cli), "kernel-cases", "--json", "--certify=off", str(case)]
    try:
        p = subprocess.run(command, capture_output=True, text=True, timeout=timeout, errors="replace", env=env)
    except subprocess.TimeoutExpired:
        return {"verdict": LATE, "why": f"over {timeout:g} s", "seconds": time.monotonic() - start}
    try:
        r = json.loads(p.stdout)[0]
    except (ValueError, IndexError, KeyError):
        lines = p.stderr.strip().splitlines()
        return {"verdict": CRASHED, "why": f"exit {p.returncode}: {lines[-1][:300] if lines else ''}", "seconds": time.monotonic() - start}
    v, why = verdict(r)
    m = r.get("measured") or {}
    return {"verdict": v, "why": why, "seconds": r.get("seconds"), "volume_mm3": m.get("volume_mm3"), "area_mm2": m.get("area_mm2")}


def slower(old, new):
    a, b = old.get("seconds"), new.get("seconds")
    return a is not None and b is not None and b > SLOWER * a and b >= a + SLOWER_S


def finding(old, new):
    if new["verdict"] == NOT_RUN or old["verdict"] == NOT_RUN:
        return "not run"
    if new["verdict"] == WRONG:
        return "wrong shape" if old["verdict"] != WRONG else "wrong on both"
    if new["verdict"] != RIGHT:
        return "refused" if old["verdict"] == RIGHT else "refused on both" if old["verdict"] != WRONG else "refused, wrong before"
    if old["verdict"] != RIGHT:
        return "better"
    return "slower" if slower(old, new) else "as good"


def one(case, clis, timeout):
    # The two builds in turn, so that a busy moment of the machine meets both.
    old, new = (run(c, case, timeout) for c in clis)
    # Any part that could be the slower one: the old build's first run may itself have been held up.
    if old["verdict"] == new["verdict"] == RIGHT and new["seconds"] >= SLOWER_S:
        for _ in range(RERUNS):
            for r, c in zip((old, new), clis):
                again = run(c, case, timeout)
                if again["verdict"] == RIGHT:
                    r["seconds"] = min(r["seconds"], again["seconds"])
    want = json.loads((case / "expected.json").read_text())
    return {"case": f"{case.parent.name}/{case.name}", "group": case.parent.name, "finding": finding(old, new), "old": old, "new": new,
            "worked_out_mm3": want.get("worked_out_mm3", want.get("volume_mm3")), "path": str(case)}


WORSE = ("wrong shape", "refused", "slower")


def report(rows, names):
    old, new = names
    n, worse = collections.Counter(r["finding"] for r in rows), [r for r in rows if r["finding"] in WORSE]
    ran = len(rows) - n["not run"]
    out = [f"# {new} beside {old}: {ran:,} parts", ""]
    out.append(f"**{len(worse):,} of {ran:,} are worse on {new}:** {n['wrong shape']} wrong without a message, {n['refused']} refused, {n['slower']} slower.")
    out += ["", f"| What | Parts |", "|---|---|"]
    words = {"as good": "right on both, and not slower", "better": f"right only on {new}", "wrong shape": f"wrong on {new} without a message, not on {old}",
             "refused": f"right on {old}, refused on {new}", "slower": f"right on both, {new} more than twice as slow",
             "wrong on both": "not the expected shape on either: check the expected value first", "refused on both": "refused on both",
             "refused, wrong before": f"refused on {new}, wrong on {old}", "not run": "the case itself could not be read"}
    out += [f"| {w} | {n[k]:,} |" for k, w in words.items() if n[k]]
    both = [r for r in rows if r["old"]["verdict"] == r["new"]["verdict"] == RIGHT and r["old"]["seconds"] and r["new"]["seconds"]]
    if both:
        a, b = (sum(r[k]["seconds"] for r in both) for k in ("old", "new"))
        ratios = sorted(r["new"]["seconds"] / r["old"]["seconds"] for r in both)
        out += ["", f"**Time**, over the {len(both):,} parts right on both: {old} {a:.1f} s, {new} {b:.1f} s in all. The middle part takes {ratios[len(ratios) // 2]:.2f} times as long on {new}."]
    if worse:
        groups = collections.defaultdict(collections.Counter)
        size = collections.Counter(r["group"] for r in rows)
        for r in worse:
            groups[r["group"]][r["finding"]] += 1
        out += ["", "## By kind of part", "", "| Kind | Parts | Wrong | Refused | Slower |", "|---|---|---|---|---|"]
        out += [f"| {g} | {size[g]} | {c['wrong shape']} | {c['refused']} | {c['slower']} |" for g, c in sorted(groups.items(), key=lambda x: (-sum(x[1].values()), x[0]))]
    for k, title in (("wrong shape", "Wrong without a message"), ("refused", f"Refused, right on {old}"), ("slower", "Slower"), ("wrong on both", "Not as expected on both")):
        some = [r for r in rows if r["finding"] == k]
        if some:
            out += ["", f"## {title}", ""]
        for r in some[:200]:
            what = f"{r['old']['seconds']:.2f} s, now {r['new']['seconds']:.2f} s" if k == "slower" else r["new"]["why"].replace("\n", " ")[:260]
            out.append(f"- `{r['case']}`: {what}")
        if len(some) > 200:
            out.append(f"- and {len(some) - 200} more, in results.jsonl")
    return "\n".join(out) + "\n", bool(worse)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--old", required=True)
    p.add_argument("--new", required=True)
    p.add_argument("--names", nargs=2, default=["solidcore", "scx"])
    p.add_argument("--out", required=True)
    p.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 2))
    p.add_argument("--timeout", type=float, default=120)
    p.add_argument("cases", nargs="+")
    a = p.parse_args()
    cases = cases_in(a.cases)
    if not cases:
        sys.exit("no case found: a case is a folder with recipe.json and expected.json")
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    for cli in (a.old, a.new):
        run(cli, cases[0], a.timeout)  # Not counted: reads the program from the disk.
    rows = []
    with ThreadPoolExecutor(a.jobs) as pool, open(out / "results.jsonl", "w", encoding="utf-8") as f:
        for r in pool.map(lambda c: one(c, (a.old, a.new), a.timeout), cases):
            rows.append(r)
            f.write(json.dumps(r) + "\n")
            f.flush()
    text, worse = report(rows, a.names)
    (out / "report.md").write_text(text, encoding="utf-8")
    print(text)
    return 1 if worse else 0


if __name__ == "__main__":
    sys.exit(main())
