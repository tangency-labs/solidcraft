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
A different number of faces, edges or points, or another kind of surface, is not a fault. Neither is
another wording of a refusal the case expects. Counted apart, to be looked at one by one: a part with
the right shape that fails another check (a round that doesn't meet its faces smoothly, a reading), one
the kernel's own check could not decide, one that builds where a refusal is expected, and one that is
within the case's tolerance on both builds with volumes that differ by more than a millionth.
Some older cases expect a refusal, or a smaller radius, where a round or chamfer on outside edges runs
over its neighbours. That builds now, so these are graded by the volume worked out for the whole round
(OVERFLOW). A round in an inside corner that runs past its faces is still to be refused.
A body that cannot be shown (no display mesh) is a wrong shape.

"Common" parts use only the everyday commands, on lines, arcs and circles.

Writes DIR/results.jsonl (one line a case) and DIR/report.md. Exit 1 when something is worse.
"""
import argparse
import collections
import json
import math
import os
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

SLOWER, SLOWER_S, RERUNS = 2.0, 0.25, 2
SAME_VOLUME = 1e-6
# How a shape is cut into faces, not what it is.
COUNTS = {"faces", "edges", "vertices", "surface_types", "splines", "boundary_edges"}
SHAPE = {"volume_mm3", "area_mm2", "bbox.min", "bbox.max", "center_of_mass", "body_count", "shells", "record_valid", "measure", "watertight", "mesh"}
_R10 = 24000 - 23152.10911956762  # two R10 rounds on a 15 mm wide end, 20 high: the area under either, by Simpson
OVERFLOW = {
    "4782-fillet-two-end-verticals-past-a-full-round": 24000 - _R10,
    "4782-fillet-two-end-verticals-past-a-full-round-reduce-fit": 24000 - _R10,
    "477-fillet-cube-corner-rounds-as-wide-as-faces-refused": 4 / 3 * math.pi * 20**3 / 8,  # an eighth of a ball
    "477-fillet-cube-corner-rounds-as-wide-as-faces-reduce-fit": 4 / 3 * math.pi * 20**3 / 8,
    # The hole's block less a cone round the hole, cut off at the block's bottom, by Simpson.
    "1390-chamfer-hole-rim-touching-bottom": 8000 - 500 * math.pi - 139.69549530758127,
}
RIGHT, WRONG, REFUSED, CRASHED, LATE, NOT_RUN = "right", "wrong", "refused", "crashed", "timed out", "not run"
OTHER, UNDECIDED, BUILT, DIFFERS = "another check fails", "not decided", "built, not refused", "volumes differ"
COMMON = {"solid." + c for c in ("box cylinder sphere cone torus extrude revolve hole fillet chamfer shell draft split_body press_pull combine "
                                 "mirror sweep loft pattern.rectangular pattern.circular pattern.path remove").split()}


def cases_in(folders):
    found = []
    for f in map(Path, folders):
        found += [f] if (f / "recipe.json").is_file() else sorted(p.parent for p in f.rglob("recipe.json"))
    return [c for c in found if (c / "expected.json").is_file()]


def common(case, depth=0):
    """Whether the case uses only everyday commands, those of the cases it builds on included."""
    recipe = json.loads((case / "recipe.json").read_text(encoding="utf-8"))
    commands = recipe.get("commands") if isinstance(recipe, dict) else recipe
    if not isinstance(commands, list) or depth > 32:
        return False
    for c in commands:
        name, given = c.get("command", ""), c.get("params") or {}
        if name in COMMON:
            if given.get("thread"):
                return False
        elif not name.startswith(("sketch.", "inspect.")) or "spline" in name or "text" in name or "ellipse" in name:
            return False
    base = recipe.get("base") if isinstance(recipe, dict) else None
    return common((case / base).resolve(), depth + 1) if base else True


def commands(case):
    """The case's commands, after those of the cases it builds on."""
    recipe = json.loads((case / "recipe.json").read_text(encoding="utf-8"))
    if not isinstance(recipe, dict):
        return recipe
    return (commands((case / recipe["base"]).resolve()) if recipe.get("base") else []) + recipe["commands"]


def by_volume(case, volume, folder):
    """A copy of the case in `folder` that asks for this volume and one closed body."""
    copy = Path(folder) / case.parent.name / case.name
    copy.mkdir(parents=True)
    (copy / "recipe.json").write_text(json.dumps({"commands": commands(case)}))
    (copy / "expected.json").write_text(json.dumps({"sources": ["tangency-labs/solidcraft#42580"], "what": case.name, "source": "analytic", "method": "the whole round or chamfer, by hand",
                                                    "volume_mm3": [volume * (1 - 1e-6), volume * (1 + 1e-6)], "body_count": 1}))
    return copy


def verdict(r):
    """One graded case as (verdict, why)."""
    status, error = r.get("status"), r.get("error") or ""
    if status == "crash":
        return CRASHED, error
    if error.startswith(("recipe.json", "expected.json")):
        return NOT_RUN, error
    if error.startswith("succeeded where"):
        return BUILT, error
    if status == "pass" and r.get("refused_with") or error.startswith("refused, but not because"):
        return RIGHT, ""
    if r.get("checks") is None:
        return (RIGHT, "") if status == "pass" else (REFUSED, error or "no reason given")
    bad = [c for c in r["checks"] if not c.get("ok") and c.get("check") not in COUNTS]
    open_ = [c for c in bad if "0 defect(s)" in str(c.get("got")) and "undecided" in str(c.get("got"))]
    off = [c for c in bad if c not in open_ and (c.get("check") in SHAPE or str(c.get("check")).endswith("_check"))]
    why = "; ".join(f"{c.get('check')} {short(c.get('got'))} for {short(c.get('want'))}" for c in (off or bad)[:4])
    if off:
        return WRONG, why
    if len(open_) < len(bad):
        return OTHER, why
    return (UNDECIDED, why) if bad else (RIGHT, "")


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
    return {"verdict": v, "why": why, "seconds": r.get("seconds"), "volume_mm3": m.get("volume_mm3"), "area_mm2": m.get("area_mm2"), "mesh": r.get("mesh"), "kernel": r.get("kernel")}


def slower(old, new):
    a, b = old.get("seconds"), new.get("seconds")
    return a is not None and b is not None and b > SLOWER * a and b >= a + SLOWER_S


def mesh_opened(old, new):
    """Whether the new build's display mesh has open or overlapping edges, and the old build's none."""
    a, b = old.get("mesh"), new.get("mesh")
    if not a or not b:
        return False
    return any(b.get(k) and not a.get(k) for k in ("open_edges", "over_shared_edges", "unmeshed"))


def finding(old, new):
    if new["verdict"] == NOT_RUN or old["verdict"] == NOT_RUN:
        return "not run"
    if (new.get("mesh") or {}).get("unmeshed") and not (old.get("mesh") or {}).get("unmeshed"):
        return "wrong shape"
    if new["verdict"] == WRONG:
        return "wrong shape" if old["verdict"] != WRONG else "wrong on both"
    if new["verdict"] in (OTHER, UNDECIDED, BUILT):
        return "as good" if old["verdict"] == new["verdict"] else new["verdict"]
    if new["verdict"] != RIGHT:
        return "refused" if old["verdict"] == RIGHT else "refused on both" if old["verdict"] != WRONG else "refused, wrong before"
    if old["verdict"] != RIGHT:
        return "better"
    a, b = old.get("volume_mm3"), new.get("volume_mm3")
    if a and b and abs(b - a) > SAME_VOLUME * abs(a):
        return DIFFERS
    return "slower" if slower(old, new) else "as good"


def one(case, clis, timeout):
    if case.name in OVERFLOW:
        with tempfile.TemporaryDirectory(prefix="kernel-compare-case-") as folder:
            r = one_as_given(by_volume(case, OVERFLOW[case.name], folder), clis, timeout)
        return {**r, "path": str(case), "outdated": True}
    return one_as_given(case, clis, timeout)


def one_as_given(case, clis, timeout):
    # The two builds in turn, so that a busy moment of the machine meets both.
    old, new = (run(c, case, timeout) for c in clis)
    # Any part that could be the slower one: the old build's first run may itself have been held up.
    if old["verdict"] == new["verdict"] == RIGHT and new["seconds"] >= SLOWER_S:
        for _ in range(RERUNS):
            for r, c in zip((old, new), clis):
                again = run(c, case, timeout)
                if again["verdict"] == RIGHT:
                    r["seconds"] = min(r["seconds"], again["seconds"])
    want = json.loads((case / "expected.json").read_text(encoding="utf-8"))
    return {"case": f"{case.parent.name}/{case.name}", "group": case.parent.name, "common": common(case), "mesh_opened": mesh_opened(old, new), "finding": finding(old, new), "old": old, "new": new,
            "worked_out_mm3": want.get("worked_out_mm3", want.get("volume_mm3")), "path": str(case)}


WORSE = ("wrong shape", "refused", "slower")


def report(rows, names):
    old, new = names
    n, worse = collections.Counter(r["finding"] for r in rows), [r for r in rows if r["finding"] in WORSE]
    ran = len(rows) - n["not run"]
    out = [f"# {new} beside {old}: {ran:,} parts", ""]
    out.append(f"**{len(worse):,} of {ran:,} are worse on {new}:** {n['wrong shape']} wrong without a message, {n['refused']} refused, {n['slower']} slower.")
    out += ["", "| What | Parts | Common ones |", "|---|---|---|"]
    words = {"as good": "right on both, and not slower", "better": f"right only on {new}", "wrong shape": f"wrong on {new} without a message, not on {old}",
             "refused": f"right on {old}, refused on {new}", "slower": f"right on both, {new} more than twice as slow",
             OTHER: f"right shape on {new}, but another check fails that passes on {old}", UNDECIDED: f"right shape, but {new}'s own check can't decide",
             BUILT: f"{new} builds it, a refusal was expected", DIFFERS: "within the tolerance on both, but the volumes differ", "wrong on both": "not the expected shape on either: check the expected value first", "refused on both": "refused on both",
             "refused, wrong before": f"refused on {new}, wrong on {old}", "not run": "the case itself could not be read"}
    usual = collections.Counter(r["finding"] for r in rows if r["common"])
    out += [f"| {w} | {n[k]:,} | {usual[k]:,} |" for k, w in words.items() if n[k]]
    outdated = [f"`{r['case']}` ({new}: {r['new']['verdict']})" for r in rows if r.get("outdated")]
    if outdated:
        out += ["", "Our case is outdated, graded by the volume of the whole round: " + ", ".join(outdated)]
    opened = [r["case"] for r in rows if r["mesh_opened"]]
    if opened:
        out += ["", f"The display mesh is open on {new} only: " + ", ".join(f"`{c}`" for c in opened[:40])]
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
    for k, title in (("wrong shape", "Wrong without a message"), ("refused", f"Refused, right on {old}"), ("slower", "Slower"), (OTHER, "Right shape, another check fails"),
                     (UNDECIDED, "Right shape, the kernel's check can't decide"), (BUILT, "Built where a refusal was expected"), (DIFFERS, "Volumes differ, both within the tolerance"), ("wrong on both", "Not as expected on both")):
        some = [r for r in rows if r["finding"] == k]
        if some:
            out += ["", f"## {title}", ""]
        for r in some[:200]:
            a, b = r["old"], r["new"]
            if k == "slower":
                what = f"{a['seconds']:.2f} s, now {b['seconds']:.2f} s"
            elif k == DIFFERS:
                what = f"{a['volume_mm3']:.9g}, now {b['volume_mm3']:.9g}, expected {short(r['worked_out_mm3'])}"
            else:
                what = b["why"].replace("\n", " ")[:260] or "no display mesh"
            out.append(f"- `{r['case']}`{' (common)' if r['common'] else ''}: {what}")
        if len(some) > 200:
            out.append(f"- and {len(some) - 200} more, in results.jsonl")
    out += ["", "## Which kernel answered", ""]
    for side, name in (("old", old), ("new", new)):
        kernels = collections.Counter(r[side].get("kernel") or f"none named ({r[side]['verdict']})" for r in rows)
        sized = sum(1 for r in rows if r[side].get("volume_mm3") is not None)
        out.append(f"- {name}: " + ", ".join(f"{k} {c:,}" for k, c in kernels.most_common()) + f"; a volume measured in {sized:,} of {len(rows):,}")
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
