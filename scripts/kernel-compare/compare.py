#!/usr/bin/env python3
"""Run the same parts on two builds of solidcraft-cli and report where the second one is worse (#42580).

Usage: compare.py --old CLI --new CLI --out DIR [--jobs N] [--timeout S] [--names OLD NEW] CASES...

CASES are folders of cases in the format of tests/kernel-cases (recipe.json, expected.json), or
folders above such; parts.py writes the everyday parts. Each case runs in a process of its own, so a
crash or a hang costs that case only, with "Certify geometry" off, as the app builds a new design.

Worse, as https://github.com/tangency-labs/solidcraft/issues/42580#issuecomment-8189219439 says:
- wrong shape: built without a message, but its volume, area, size or place is off where the case gives it,
  or it isn't closed;
- refused: a message, a crash or a time-out where the old build makes it right, or makes a shape that
  only fails another check;
- sharp edge along a round: a blend that should meet its faces smoothly has an edge with a measured angle there,
  which the old build has not, and nothing says so;
- fell back: the new build handed work back to the old kernel, so neither its shape nor its time is its own;
- slower: more than twice the time and at least 0.25 s more, the fastest of three runs on each.
A different number of faces, edges or points, or another kind of surface, is not a fault. Neither is
another wording of a refusal the case expects, if the same step refuses on both builds. Counted apart, to
be looked at one by one: a part that builds but fails another check (a round that can't be shown to meet
its faces smoothly, a reading, an exported file), one the kernel's own check could not decide, one that builds where
a refusal is expected, one refused at another step or as not supported where a refusal is expected, and one
that passes on both builds with a volume, area, number of bodies or centre of mass that differs by more than
a millionth. That last list is also where a feature in the wrong place shows, if the case gives no place.
Some older cases expect a refusal, or a smaller radius, where a round or chamfer on outside edges runs
over its neighbours. That builds now, so these are graded by the volume worked out for the whole round
(OVERFLOW). Two more ask to reduce the radius until it fits: there the smaller round and the whole one are both
accepted (ALSO_RIGHT). Where only the new build makes the whole round, that is changed behaviour, not a gain. A
round in an inside corner that runs past its faces is still to be refused. Where two rules are as good, such as a chamfer's distance measured straight or along a curved face, both volumes are accepted
(ALSO_RIGHT). Where we have chosen one of the two, the other is listed apart, as differing from the rule
we chose (CHOSEN). Three cases mean a setting that they don't name, and get it by name on both builds (STATED);
they also run as they are, and the report shows where that gives another result. Slower is counted beside whatever
else is found about a part.
The mesh counted here is the proved one (Body::mesh): GLB export uses it with "Certify geometry" on. The window
and a plain export may draw another. So a body without a proved mesh is listed under "another check fails".

A CASE may also be a saved design (.sc), or a folder of them. Both builds open it and rebuild it from its
steps, and the rebuilt bodies are compared: number, volume, area and place. The app may keep a body as it was
saved when a rebuild comes out differently, so the rebuilt ones are asked for (Use Rebuilt Body); otherwise
the change would not show.

"Common" parts use only the everyday commands, on lines, arcs and circles.

Writes DIR/results.jsonl (one line a case, with what each build answered) and DIR/report.md. With --regrade
RESULTS.jsonl nothing is run: the stored answers are graded again. Exit 1 when something is worse.
"""
import argparse
import collections
import json
import math
import os
import re
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

SLOWER, SLOWER_S, RERUNS = 2.0, 0.25, 2
SAME_VOLUME = 1e-6
# How a shape is cut into faces, not what it is.
COUNTS = {"faces", "edges", "vertices", "surface_types", "splines"}
SHAPE = {"volume_mm3", "area_mm2", "bbox.min", "bbox.max", "center_of_mass", "body_count", "shells", "record_valid", "measure", "watertight", "mesh"}
_R10 = 24000 - 23152.10911956762  # two R10 rounds on a 15 mm wide end, 20 high: the area under either, by Simpson
OVERFLOW = {
    "4782-fillet-two-end-verticals-past-a-full-round": 24000 - _R10,
    "477-fillet-cube-corner-rounds-as-wide-as-faces-refused": 4 / 3 * math.pi * 20**3 / 8,  # an eighth of a ball
    # The hole's block less a cone round the hole, cut off at the block's bottom, by Simpson.
    "1390-chamfer-hole-rim-touching-bottom": 8000 - 500 * math.pi - 139.69549530758127,
}


def _along(distance, radius, below):
    """What a chamfer takes off or fills in the section, its foot `distance` along a circle that starts at the angle `below`."""
    turn = distance / radius
    return distance * radius * (math.sin(below + turn) - math.sin(below)) / 2 - radius**2 / 2 * (turn - math.sin(turn))


def _tip(d):
    """A plate 10 high whose wall R21 leaves the back face at the edge, tangent to it: d R (1 - cos turn) / 2 off, less the wall's segment."""
    return 10 * (21 * (41.166666666666664 + 21) - math.pi * 21**2 / 4 - (d * 21 * (1 - math.cos(d / 21)) / 2 - 21**2 / 2 * (d / 21 - math.sin(d / 21))))


# The volume by another rule that is as good, next to the case's own: a chamfer's distance measured along the curved face, a
# turn of d/R, where the case has it straight; what lies on a pin left standing on it; nothing cut below a pocket's floor.
ALSO_RIGHT = {
    # Asked to reduce the radius until it fits: the whole round, which fits now.
    "4782-fillet-two-end-verticals-past-a-full-round-reduce-fit": 24000 - _R10,
    "477-fillet-cube-corner-rounds-as-wide-as-faces-reduce-fit": 4 / 3 * math.pi * 20**3 / 8,
    # The pipe R10 dips 4 into the plate: the edge is at (8, -6) from its axis. 60 long.
    "cov-fillet-section-chamfer-pipe-on-plate-2": 24000 + 60 * (100 * math.pi - (100 * math.acos(0.6) - 48) + _along(2, 10, math.atan2(-6, 8))),
    "851-chamfer-knife-edge-tip-5": _tip(5),
    "851-chamfer-knife-edge-tip-2-box-less-cylinder": _tip(2),
    "851-chamfer-knife-edge-tip-2-sketched": _tip(2),
    # The chamfer reaches 1 in over the pin R8: 2 sqrt(64 - y^2) (y - 7) dy from 7 to 8 stays.
    "4055-chamfer-bar-edge-over-joined-pin": 1920 * math.pi + 29550 + 2 / 3 * 15**1.5 - 7 * (64 * math.acos(7 / 8) - 7 * math.sqrt(15)),
    # The pocket is 5 deep, the chamfer 5.5: the groove 0.5 deep round the floor's 100 mm of edge stays.
    "every-chamfer-pocket-rim-5-5-past-the-floor": 21000 - 50 * 5.5**2 - 4 / 3 * 5.5**3 + 50 * 0.5**2 + 4 / 3 * 0.5**3,
}
# Of these, the ones where we have chosen the case's own volume: a chamfer deeper than a pocket cuts on as a groove.
# And the refusals we have chosen: a round in an inside corner that is too big for its faces.
CHOSEN = {"every-chamfer-pocket-rim-5-5-past-the-floor", "every-l-bracket-inside-bend-r36-refused"}
# Cases whose volume needs a setting that they leave to the default, which the builds may choose differently: said to both.
STATED = {
    "3435-fillet-larger-than-top-ring": {"overflow": "roll_past"},
    "1080-fillet-sloped-basin-1-mm-rim-r4": {"overflow": "roll_past"},
    "012-variable-into-rounded-corner": {"tangent_chain": False},
}
# Of the cases that ask to reduce: what the whole round is, there, is no better answer than the reduced one.
REDUCES = {n for n in ALSO_RIGHT if n.endswith("-reduce-fit")}
RIGHT, WRONG, REFUSED, CRASHED, LATE, NOT_RUN = "right", "wrong", "refused", "crashed", "timed out", "not run"
OPENS_DIFFERENTLY = "saved design comes out differently"
DESIGNS = "saved designs"
CHANGED = "changed behaviour"
NOT_CHOSEN = "differs from the rule we chose"
SHARP = "sharp edge along a round"
# The smoothness reading gives no angle where a round runs out to a point, at the very end of its seam. These parts' seams were
# measured along their whole length on the exported STEP files of the new build, with another reader. That holds for this one commit of scx only.
MEASURED_ON = "94b35ca2b2508e345b1fd06f28029cd9dedbb413"
SMOOTH_INSIDE = {
    "1207-fillet-bar-top-edge-and-boss-arc-together", "1207-fillet-bar-top-edge-and-boss-arc-together-curvature-corners", "1207-fillet-bar-top-edge-and-boss-arc-together-reduce-fit",
    "1207-fillet-bar-top-edge-and-boss-arc-together-taper-fit", "cov-fillet-turn-swept-boss-base-r1", "cov-junction-tee-equal-round", "cov-junction-y-junction-120-round",
    "report-drafted-peg-front-and-concave-rounds-together-r2", "report-peg-concave-round-r3-then-front-round-r1-5", "report-peg-concave-round-then-front-round-r2",
    "report-peg-front-and-concave-rounds-together-r2", "report-peg-front-round-r1-5-then-concave-round-r3", "report-peg-front-round-then-concave-round-r2",
    "report-peg-step-front-and-concave-rounds-together-r2",
}
# What is known about the sharp edge that a part's reading names. Whether it counts is decided in new_sharp_edge.
SHARP_NOTE = {
    "556-fillet-edge-ending-on-curved-boss": "scx ends the round flat before the curved wall, by its own rule",
    "4174-fillet-cylinder-base-arc-ending-at-block-edge": "the sharp edges it reads are the block's own and those of its front face, where the round ends",
    "1207-fillet-bar-top-edge-after-boss-arc-round-partial-chain": "the round of the picked edge alone stops with a flat end, whose edge is sharp; the command warns that the edge it runs on into stays sharp",
}
# Parts whose sharp edges belong to the shape. They are excused only while the volume, area and centre are the old build's.
SHARP_IN_BOTH = {"4174-fillet-cylinder-base-arc-ending-at-block-edge"}
OTHER, UNDECIDED, BUILT, DIFFERS = "another check fails", "not decided", "built, not refused", "measures differ"
REWORDED, FELL_BACK, LOST, CRASHES = "refused for another reason", "fell back", "refused, another check failed before", "crashes, not right before"
COMMON = {"solid." + c for c in ("box cylinder sphere cone torus extrude revolve hole fillet chamfer shell draft split_body press_pull combine "
                                 "mirror sweep loft pattern.rectangular pattern.circular pattern.path remove").split()}


# What such a case is with the setting left out, by the builds' own default, worked out by hand; and what went on where a build differs.
# Both builds keep the far edge of the face beside a new fillet: the ball touches that edge instead of the face past it.
LEFT_OUT = {
    # Ball 6.9 inside the wall R7, its centre 0.1 off the axis, touching the boss's foot at 2.7.
    "3435-fillet-larger-than-top-ring": (7187.433698, "rolls past the far edge without saying so, although the default is to keep it"),
    # Ball 4 against the basin's sloped wall, touching the rim's outer edge.
    "1080-fillet-sloped-basin-1-mm-rim-r4": (144516.393593, "rolls past the far edge without saying so, although the default is to keep it"),
    "012-variable-into-rounded-corner": (None, "can't follow the smooth chain of edges, rounds the picked edge alone and says so in a warning"),
}
SHAPED = (RIGHT, WRONG, OTHER, UNDECIDED, BUILT)


def cases_in(folders):
    found = []
    for f in map(Path, folders):
        if f.suffix == ".sc" and f.is_file() or (f / "recipe.json").is_file():
            found.append(f)
        else:
            found += sorted(p.parent for p in f.rglob("recipe.json")) + sorted(f.rglob("*.sc"))
    return [c for c in found if c.suffix == ".sc" or (c / "expected.json").is_file()]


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


def asked(case, folder):
    """The case in `folder`, asking for the centre of mass too where it doesn't, so that the answer names it."""
    want = json.loads((case / "expected.json").read_text(encoding="utf-8"))
    if want.get("outcome") == "refused" or want.get("missing") or want.get("center_of_mass") is not None:
        return case, False
    copy = Path(folder) / "asked" / case.parent.name / case.name
    copy.mkdir(parents=True)
    here = json.dumps(str(case.resolve()))[1:-1]
    recipe = json.loads((case / "recipe.json").read_text(encoding="utf-8").replace("$CASE", here))
    if isinstance(recipe, dict) and recipe.get("base"):
        recipe["base"] = str((case / recipe["base"]).resolve())
    (copy / "recipe.json").write_text(json.dumps(recipe), encoding="utf-8")
    (copy / "expected.json").write_text(json.dumps({**want, "center_of_mass": [0, 0, 0]}), encoding="utf-8")
    return copy, True


def by_volume(case, volume, folder):
    """A copy of the case in `folder` that asks for this volume and one closed body."""
    copy = Path(folder) / case.parent.name / case.name
    copy.mkdir(parents=True)
    (copy / "recipe.json").write_text(json.dumps({"commands": commands(case)}))
    (copy / "expected.json").write_text(json.dumps({"sources": ["tangency-labs/solidcraft#42580"], "what": case.name, "source": "analytic", "method": "the whole round or chamfer, by hand",
                                                    "volume_mm3": [volume * (1 - 1e-6), volume * (1 + 1e-6)], "body_count": 1}))
    return copy


def stated(case, params, folder):
    """A copy of the case in `folder` whose last command names these settings."""
    copy = Path(folder) / case.parent.name / case.name
    copy.mkdir(parents=True)
    steps = commands(case)
    steps[-1] = {**steps[-1], "params": {**steps[-1]["params"], **params}}
    (copy / "recipe.json").write_text(json.dumps({"commands": steps}), encoding="utf-8")
    (copy / "expected.json").write_text((case / "expected.json").read_text(encoding="utf-8"), encoding="utf-8")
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
    if error.startswith("refused, but not because"):
        return REWORDED, error
    if r.get("checks") is None:
        return (RIGHT, "") if status == "pass" else (REFUSED, error or "no reason given")
    bad = [c for c in r["checks"] if not c.get("ok") and c.get("check") not in COUNTS]
    open_ = [c for c in bad if re.search(r"\b0 defect", str(c.get("got"))) and "undecided" in str(c.get("got"))]
    mesh = r.get("mesh") or {}
    hole = bool(mesh.get("open_edges") or mesh.get("over_shared_edges") or mesh.get("unmeshed"))
    off = [c for c in bad if c not in open_ and is_shape(c, hole)]
    why = "; ".join(f"{c.get('check')} {short(c.get('got'))} for {short(c.get('want'))}" for c in (off or bad)[:4])
    if off:
        return WRONG, why
    if len(open_) < len(bad):
        return OTHER, why
    return (UNDECIDED, why) if bad else (RIGHT, "")


def is_shape(check, hole):
    """Whether a check that fails means a wrong shape. Edges of one face only are a hole where none is wanted, if the mesh
    is open too: a kernel may keep the seam of a whole ball or cylinder as such an edge."""
    name, defects = str(check.get("check")), re.search(r"\b(\d+) defect", str(check.get("got")))
    if defects and int(defects[1]) == str(check["got"]).count("VertexNotManifold {") > 0:
        return False  # Two parts of the skin that meet in a point: the shape asked for may have such a point.
    return name in SHAPE or name.endswith("_check") or name == "boundary_edges" and hole and check.get("want") in (0, [0, 0])


def graded(r, name):
    """What is kept of one build's answer to the case `name`: the grade, the measures and the answer itself."""
    centre = next((c.get("got") for c in r.get("checks") or [] if c.get("check") == "center_of_mass"), None)
    own, along = r, False
    if r.get("checks") is not None:
        checks = [c for c in r["checks"] if not (c.get("check") == "center_of_mass" and r.get("centre_added"))]
        if name in ALSO_RIGHT:
            for i, c in enumerate(checks):
                off = abs(c["got"] - ALSO_RIGHT[name]) if c.get("check") == "volume_mm3" else math.inf
                if off <= SAME_VOLUME * ALSO_RIGHT[name] and isinstance(c.get("want"), float) and off < abs(c["got"] - c["want"]):
                    checks[i], along = {**c, "ok": True}, True
        if along and name in REDUCES:
            # The whole round may leave nothing of its faces: then there is no seam to be smooth.
            checks = [c for c in checks if not (c.get("check") == "continuity_order" and str(c.get("got")).endswith("no null seams"))]
        own = {**r, "checks": checks}
    v, why = verdict(own)
    m = r.get("measured") or {}
    said = r.get("refused_with") or (r.get("error") or "" if v == REFUSED else "")
    step = re.match(r"step (\d+) ", said)
    return {"verdict": v, "why": why, "sharp": sharp_edge({"raw": r}) is not None, "sharp_in_both": name in SHARP_IN_BOTH, "seconds": r.get("seconds"), **{k: m.get(k) for k in ("volume_mm3", "area_mm2", "body_count")}, "centre": centre, "other_rule": along, "reduces": name in REDUCES, "not_chosen": name in CHOSEN and (along or v == BUILT),
            "refuses": bool(r.get("refused_with")), "step": int(step[1]) if step else None, "unsupported": "not supported yet" in said or "unported" in said,
            "mesh": r.get("mesh"), "kernel": r.get("kernel"), "fallbacks": r.get("fallbacks") or {}, "raw": r}


def sharp_edge(side):
    """The angle in degrees that the smoothness check read at an edge of a round, or None: it failed otherwise or gave no angle."""
    for c in (side.get("raw") or {}).get("checks") or []:
        if c.get("check") == "continuity_order" and not c.get("ok") and isinstance(c.get("got"), dict):
            worst = (c["got"].get("worst_edge") or {}).get("next_order_metric") or {}
            if worst.get("metric") == "normal_angle_deg" and worst.get("value") is not None:
                return worst["value"]
    return None


def new_sharp_edge(old, new):
    """Whether the new build leaves a sharp edge along a round where the old build made a shape without one."""
    if not new.get("sharp") or old.get("sharp") or old.get("refuses") or old["verdict"] not in SHAPED:
        return False
    return not new.get("sharp_in_both") or bool(moved(old, new))


def smoothness(row):
    """What is known about a part whose smoothness check fails, in words, or an empty text."""
    name = row["case"].rsplit("/", 1)[-1]
    if not any(c.get("check") == "continuity_order" and not c.get("ok") for c in (row["new"].get("raw") or {}).get("checks") or []):
        return ""
    angle = sharp_edge(row["new"])
    if angle is not None:
        what = f"an edge is {angle:.3g} degrees sharp" + (f": {SHARP_NOTE[name]}" if name in SHARP_NOTE else "")
        if row["finding"] == SHARP:
            return what
        if row["old"].get("refuses"):
            return f"{what}. The case allows a refusal, which the other build gives"
        return f"{what}. Volume, area and centre are the other build's" if name in SHARP_IN_BOTH else what
    return f"smooth along the seam, not readable at its end (measured on scx {MEASURED_ON[:10]})" if name in SMOOTH_INSIDE else "smoothness not readable at the seam's end, and not measured along it"


def short(v):
    if isinstance(v, float):
        return f"{v:.6g}"
    if isinstance(v, list):
        return "[" + ", ".join(short(x) for x in v) + "]"
    return str(v)[:160]


def run(cli, case, timeout):
    """One case on one build, with an environment and settings of its own: nothing of the user's."""
    with tempfile.TemporaryDirectory(prefix="kernel-compare-") as home:
        env = {"PATH": os.environ.get("PATH", ""), "HOME": home, "TMPDIR": home, "SOLIDCRAFT_SETTINGS_DIR": home}
        copy, added = asked(case, home)
        return run_in(cli, copy, timeout, env, added)


def run_in(cli, case, timeout, env, added=False):
    command = [str(cli), "kernel-cases", "--json", "--certify=off", str(case)]
    start = time.monotonic()
    try:
        p = subprocess.run(command, capture_output=True, text=True, timeout=timeout, errors="replace", env=env)
    except subprocess.TimeoutExpired:
        return {"verdict": LATE, "why": f"over {timeout:g} s", "seconds": time.monotonic() - start}
    try:
        r = json.loads(p.stdout)[0]
    except (ValueError, IndexError, KeyError):
        lines = p.stderr.strip().splitlines()
        return {"verdict": CRASHED, "why": f"exit {p.returncode}: {lines[-1][:300] if lines else ''}", "seconds": time.monotonic() - start}
    r.pop("result_versions", None)
    return graded({**r, "centre_added": added}, case.name)


def run_design(cli, path, timeout):
    """A saved design, opened and rebuilt from its steps on one build."""
    start = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="kernel-compare-") as home:
        # Without the cache every body is built again, not read from the last run.
        env = {"PATH": os.environ.get("PATH", ""), "HOME": home, "TMPDIR": home, "SOLIDCRAFT_SETTINGS_DIR": home, "SOLIDCRAFT_NO_MODEL_CACHE": "1"}
        opened, bodies, why = design_bodies(cli, path, timeout, home, env, [])
        seconds = time.monotonic() - start
        if opened and any("Saved Model" in w for w in opened.get("warnings", [])):
            opened2, rebuilt, why = design_bodies(cli, path, timeout, home, env, [{"command": "timeline.use_rebuilt", "params": {}}])
            if rebuilt is not None or "no body of this" not in why:
                opened, bodies = opened2 or opened, rebuilt
    if opened is None:
        return {"verdict": LATE if why.startswith("over ") else REFUSED, "why": why, "seconds": seconds}
    errors = opened.get("errors") or 0
    said = [w for w in opened.get("warnings", []) if "Saved Model" not in w and "kernel route" not in w]
    if errors:
        said = failing_steps(cli, path, timeout) or said
    if bodies is None:
        late = why.startswith("over ")
        why = why or "its bodies could not be measured"
        # What opening said may name the step that failed, or have nothing to do with it: both are given.
        return {"verdict": LATE if late else REFUSED, "why": f"{' '.join(said)[:600]} Last command: {why}" if said and not late else why, "seconds": seconds, "errors": errors}
    return {"verdict": REFUSED if errors else RIGHT, "why": f"{errors} steps fail: {' '.join(said)}"[:600] if errors else "", "seconds": seconds, "errors": errors, "bodies": bodies,
            "volume_mm3": sum(b.get("volume_mm3") or 0 for b in bodies), "area_mm2": sum(b.get("area_mm2") or 0 for b in bodies)}


def failing_steps(cli, path, timeout):
    """The steps that fail and why, which only a run that stops at them says."""
    with tempfile.TemporaryDirectory(prefix="kernel-compare-") as home:
        env = {"PATH": os.environ.get("PATH", ""), "HOME": home, "TMPDIR": home, "SOLIDCRAFT_SETTINGS_DIR": home, "SOLIDCRAFT_NO_MODEL_CACHE": "1"}
        recipe = Path(home) / "open.json"
        recipe.write_text(json.dumps({"commands": [{"command": "doc.open", "params": {"path": str(Path(path).resolve())}}]}))
        try:
            p = subprocess.run([str(cli), "run", str(recipe)], capture_output=True, text=True, timeout=timeout, errors="replace", env=env)
        except subprocess.TimeoutExpired:
            return []
    lines = [line.strip() for line in p.stderr.splitlines()]
    first = next((i for i, line in enumerate(lines) if line.startswith("error:") and "failed" in line), len(lines))
    return [line for line in lines[first + 1:] if line]


def design_bodies(cli, path, timeout, home, env, extra):
    """What opening said, the bodies measured after `extra`, and what went wrong."""
    recipe = Path(home) / "open.json"
    recipe.write_text(json.dumps({"commands": [{"command": "doc.open", "params": {"path": str(Path(path).resolve())}}, *extra, {"command": "inspect.measure", "params": {}}]}))
    try:
        p = subprocess.run([str(cli), "run", str(recipe), "--results", "--allow-errors"], capture_output=True, text=True, timeout=timeout, errors="replace", env=env)
    except subprocess.TimeoutExpired:
        return None, None, f"over {timeout:g} s"
    lines = p.stderr.strip().splitlines()
    try:
        said = json.loads(p.stdout)
    except ValueError:
        return None, None, f"exit {p.returncode}: {lines[-1][:300] if lines else ''}"
    results = said if isinstance(said, list) else said.get("results") or []
    why = str(said.get("error") or "") if isinstance(said, dict) else ""
    bodies = results[-1].get("bodies") if len(results) == 2 + len(extra) and isinstance(results[-1], dict) else None
    keep = ("name", "volume_mm3", "area_mm2", "closed", "bbox", "center_of_mass")
    return results[0] if results else None, None if bodies is None else [{k: b.get(k) for k in keep} for b in bodies], why or (lines[-1][:300] if lines else "")


def other_shape(old, new):
    """How the rebuilt bodies differ, or an empty text. A body that could not be measured has no volume, not zero."""
    a, b = old["bodies"], new["bodies"]
    if len(a) != len(b):
        return f"{len(a)} bodies, now {len(b)}"
    if [x for x in a if x["volume_mm3"] is None] or [x for x in b if x["volume_mm3"] is None]:
        if sum(x["volume_mm3"] is None for x in a) != sum(x["volume_mm3"] is None for x in b):
            return "a body can be measured on one build only"
    corners = [[tuple((x.get("bbox") or {}).get(k) or ()) for k in ("min", "max")] for x in (*a, *b)]
    size = max((abs(c) for box in corners for corner in box for c in corner), default=0)
    near = max(1e-3, 1e-5 * size)

    def apart(u, v):
        """How far the boxes of the bodies `u` and `v` are apart, nothing within what counts as the same place."""
        far = max((abs(p - q) for m, n in zip(corners[u], corners[v]) for p, q in zip(m, n)), default=0)
        return far if far > near else 0

    def unlike(u, v):
        return sum(abs((u[k] or 0) - (v[k] or 0)) for k in ("volume_mm3", "area_mm2"))

    # Each body with the one in its place, the most alike of those that share a box. The bodies in their place go first.
    left, pairs = list(range(len(b))), []
    for i in sorted(range(len(a)), key=lambda i: min(apart(i, len(a) + j) for j in range(len(b)))):
        j = min(left, key=lambda j: (apart(i, len(a) + j), unlike(a[i], b[j])))
        left.remove(j)
        pairs.append((i, j))
    for i, j in pairs:
        u, v = a[i], b[j]
        if str(u["closed"]) != str(v["closed"]):
            return "a body is closed on one build only"
        for what, unit in (("volume_mm3", "mm3"), ("area_mm2", "mm2")):
            p, q = u[what] or 0, v[what] or 0
            if abs(p - q) > SAME_VOLUME * max(abs(p), abs(q), 1e-9):
                return f"{'volume' if unit == 'mm3' else 'same volume, area'} {p:.9g}, now {q:.9g} {unit}"
    for i, j in pairs:
        if apart(i, len(a) + j):
            (m, n), (p, q) = corners[i], corners[len(a) + j]
            return f"in another place or of another size: {short(list(m))} to {short(list(n))}, now {short(list(p))} to {short(list(q))}"
        m, n = a[i].get("center_of_mass"), b[j].get("center_of_mass")
        if m and n and math.dist(m, n) > near:
            return f"same box and volume, centre of mass moved by {math.dist(m, n):.3g} mm"
    return ""


def design(path, clis, timeout):
    old, new = (run_design(c, path, timeout) for c in clis)
    if old["verdict"] == new["verdict"] == RIGHT and new["seconds"] >= SLOWER_S and slower(old, new):
        for _ in range(RERUNS):
            for r, c in zip((old, new), clis):
                again = run_design(c, path, timeout)
                if again["verdict"] == RIGHT:
                    r["seconds"] = min(r["seconds"], again["seconds"])
    return {"case": f"saved designs/{path.name}", "group": DESIGNS, "common": False, "mesh_opened": False, "finding": design_finding(old, new), "old": old, "new": new, "worked_out_mm3": None, "path": str(path)}


def design_finding(old, new):
    if old["verdict"] == new["verdict"] == REFUSED:
        if (new.get("errors") or 0) > (old.get("errors") or 0):
            return "refused"
        # The same steps may fail on both and leave other bodies.
        differs = other_shape(old, new) if old.get("bodies") is not None and new.get("bodies") is not None else ""
        if differs:
            new["why"] = f"a step fails on both, and {differs}"
        return OPENS_DIFFERENTLY if differs else "refused on both"
    if old["verdict"] == new["verdict"] == RIGHT:
        new["why"] = other_shape(old, new)
        return OPENS_DIFFERENTLY if new["why"] else "slower" if slower(old, new) else "as good"
    return finding(old, new)


def is_slower(row):
    """Whether the part takes the new build too long, whatever else is found about it. Both must have made a shape."""
    return row["old"]["verdict"] in SHAPED and row["new"]["verdict"] in SHAPED and slower(row["old"], row["new"])


def slower(old, new):
    a, b = old.get("seconds"), new.get("seconds")
    return a is not None and b is not None and b > SLOWER * a and b >= a + SLOWER_S


def mesh_opened(old, new):
    """Whether the new build's proved mesh has open or overlapping edges, and the old build's none."""
    a, b = old.get("mesh"), new.get("mesh")
    if not a or not b:
        return False
    return any(b.get(k) and not a.get(k) for k in ("open_edges", "over_shared_edges", "unmeshed"))


def moved(old, new):
    """How the measures of a part differ between the builds, or an empty text. Zero is a measure like any other."""
    if old.get("other_rule") != new.get("other_rule"):
        # Two rules, both accepted, each with its own volume, area and centre: these parts are listed by name.
        a, b = old.get("body_count"), new.get("body_count")
        return f"bodies {a}, now {b}" if a != b else ""
    size = math.sqrt(max(old.get("area_mm2") or 0, new.get("area_mm2") or 0))
    for k, what, noise in (("body_count", "bodies", 0), ("volume_mm3", "volume", 1e-12 * size**3), ("area_mm2", "area", 1e-12 * size**2)):
        a, b = old.get(k), new.get(k)
        if (a is None) != (b is None):
            return f"{what} measured on one build only: {short(a)}, now {short(b)}"
        if a is not None and abs(b - a) > SAME_VOLUME * max(abs(a), abs(b)) + noise:
            return f"{what} {a:.9g}, now {b:.9g}"
    a, b = old.get("centre"), new.get("centre")
    if a and b and None not in (*a, *b) and math.dist(a, b) > SAME_VOLUME * size:
        return f"centre of mass moved by {math.dist(a, b):.3g} mm"
    return ""


def finding(old, new):
    what = finding_by_shape(old, new)
    if new.get("fallbacks") and not old.get("fallbacks") and what in ("as good", "better", "slower", DIFFERS, OTHER, UNDECIDED, "wrong on both"):
        new["why"] = "; ".join(f"{k} ({n})" for k, n in new["fallbacks"].items())
        return FELL_BACK
    return what


def finding_by_shape(old, new):
    was, now = old["verdict"], new["verdict"]
    if NOT_RUN in (was, now):
        return "not run"
    if now == WRONG:
        return "wrong shape" if was != WRONG else "wrong on both"
    if now == RIGHT and (new.get("mesh") or {}).get("unmeshed") and not (old.get("mesh") or {}).get("unmeshed"):
        new["why"] = "no proved mesh"
        return OTHER
    if now == RIGHT and was in (RIGHT, WRONG, OTHER) and new.get("reduces") and bool(old.get("other_rule")) != bool(new.get("other_rule")):
        return moved(old, new) and DIFFERS or CHANGED
    if new.get("not_chosen") and not old.get("not_chosen"):
        return NOT_CHOSEN
    if now == REWORDED:
        same = old.get("refuses") and old.get("step") is not None and old.get("step") == new.get("step")
        return "as good" if same and (old.get("unsupported") or not new.get("unsupported")) else REWORDED
    if now in (OTHER, UNDECIDED, BUILT):
        if now == OTHER and new_sharp_edge(old, new):
            return SHARP
        if was != now:
            return now
        new["moved"] = moved(old, new)
        return DIFFERS if new["moved"] else "as good"
    if now in (REFUSED, CRASHED, LATE):
        if was == RIGHT:
            return "refused"
        if was in (OTHER, UNDECIDED):
            return LOST
        if now == CRASHED and was != CRASHED:
            return CRASHES
        return "refused, wrong before" if was in (WRONG, BUILT) else "refused on both"
    if was == REWORDED:
        return "as good"
    if was != RIGHT:
        return "better"
    if new.get("refuses") or old.get("refuses"):
        # A case that allows a refusal or a shape: a refusal is worse than the shape the old build makes.
        return "as good" if old.get("refuses") and new.get("refuses") else "refused" if new.get("refuses") else "better"
    new["moved"] = moved(old, new)
    return DIFFERS if new["moved"] else "slower" if slower(old, new) else "as good"


def one(case, clis, timeout):
    if case.suffix == ".sc":
        return design(case, clis, timeout)
    if case.name in OVERFLOW:
        with tempfile.TemporaryDirectory(prefix="kernel-compare-case-") as folder:
            r = one_as_given(by_volume(case, OVERFLOW[case.name], folder), clis, timeout)
        return outdated({**r, "path": str(case), "outdated": True})
    if case.name in STATED:
        with tempfile.TemporaryDirectory(prefix="kernel-compare-case-") as folder:
            r = one_as_given(stated(case, STATED[case.name], folder), clis, timeout)
        # As the case has it, the setting left out: only shown, not graded.
        plain = [run(c, case, timeout) for c in clis]
        return {**r, "path": str(case), "left_out": {"setting": STATED[case.name], "volumes": [p.get("volume_mm3") for p in plain]}}
    return one_as_given(case, clis, timeout)


def differ(volumes):
    a, b = volumes
    return a is None or b is None or abs(a - b) > SAME_VOLUME * max(abs(a), abs(b))


def outdated(row):
    """A case that asked for a refusal, which the old build gives: that the new one builds is a change, not a gain."""
    return {**row, "finding": CHANGED} if row.get("outdated") and row["finding"] == "better" and row["old"]["verdict"] == REFUSED else row


def one_as_given(case, clis, timeout):
    # The two builds in turn, so that a busy moment of the machine meets both.
    old, new = (run(c, case, timeout) for c in clis)
    # Any part that could be the slower one: the old build's first run may itself have been held up.
    if old["verdict"] in SHAPED and new["verdict"] in SHAPED and new["seconds"] >= SLOWER_S:
        for _ in range(RERUNS):
            for r, c in zip((old, new), clis):
                again = run(c, case, timeout)
                if again["verdict"] == r["verdict"]:
                    r["seconds"] = min(r["seconds"], again["seconds"])
    want = json.loads((case / "expected.json").read_text(encoding="utf-8"))
    return {"case": f"{case.parent.name}/{case.name}", "group": case.parent.name, "common": common(case), "mesh_opened": mesh_opened(old, new), "finding": finding(old, new), "old": old, "new": new,
            "worked_out_mm3": want.get("worked_out_mm3", want.get("volume_mm3")), "path": str(case)}


WORSE = ("wrong shape", SHARP, OPENS_DIFFERENTLY, "refused", LOST, CRASHES, FELL_BACK, "slower")


def regrade(row):
    """A stored row graded again from what the builds answered."""
    if row["group"] == DESIGNS:
        return {**row, "common": False, "finding": design_finding(row["old"], row["new"])}
    name = row["case"].rsplit("/", 1)[-1]
    # A part that is run several times keeps its fastest time.
    old, new = ({**graded(side["raw"], name), "seconds": side["seconds"]} if side.get("raw") else side for side in (row["old"], row["new"]))
    return outdated({**row, "old": old, "new": new, "mesh_opened": mesh_opened(old, new), "finding": finding(old, new)})


def report(rows, names):
    old, new = names
    n, worse = collections.Counter(r["finding"] for r in rows), [r for r in rows if r["finding"] in WORSE or is_slower(r)]
    ran = len(rows) - n["not run"]
    designs = sum(r["group"] == DESIGNS for r in rows)
    only = bool(rows) and designs == len(rows)
    part = "design" if only else "part"
    out = [f"# {new} beside {old}: {ran:,} {'saved designs' if only else 'parts'}", ""]
    wrong = "" if only else f"{n['wrong shape']} wrong without a message, {n[SHARP]} with a sharp edge along a round, "
    fell_back = "" if only else f"{n[FELL_BACK]} that fell back to the old kernel, "
    counted = f"come out differently, are refused or are slower on {new}" if only else f"are worse on {new}" + (", or are saved designs that come out differently" if designs else "")
    out.append(f"**{len(worse):,} of {ran:,} {counted}:** {wrong}{n[OPENS_DIFFERENTLY]} {'' if only else 'saved designs '}that come out differently, {n['refused'] + n[LOST] + n[CRASHES]} refused, {fell_back}{sum(map(is_slower, rows))} slower. A {part} can be in more than one of these.")
    if designs:
        out.append(f"Saved designs have no expected shape, so whether one is wrong is not judged: \"right\" means that it rebuilds without an error, and one that comes out differently may be right on either build. They are rebuilt here from their steps; opening one shows the bodies it was saved with.")
    apart = [f"{n[k]} {what}" for k, what in ((OTHER, "where another check fails (smoothness, a reading, the proved mesh)"), (UNDECIDED, "that the kernel's own check can't decide"), (DIFFERS, "whose measures differ"), (NOT_CHOSEN, "that differ from the rule we chose")) if n[k]]
    if apart:
        out.append(f"Not counted as worse for that, and listed by name below: {', '.join(apart)}.")
    unmeshed = [r["case"] for r in rows if (r["new"].get("mesh") or {}).get("unmeshed") and not (r["old"].get("mesh") or {}).get("unmeshed")]
    if unmeshed:
        out.append(f"No proved mesh on {new} only: {', '.join(f'`{c}`' for c in unmeshed)}. With \"Certify geometry\" on, their GLB and STL export is refused there.")
    beside = [r for r in worse if is_slower(r) and r["finding"] != "slower"]
    out += ["", "| What | Designs |" if only else "| What | Parts | Common ones |", "|---|---|" if only else "|---|---|---|"]
    words = {"as good": "right on both, and not slower", "better": f"right only on {new}", "wrong shape": f"wrong on {new} without a message, not on {old}",
             OPENS_DIFFERENTLY: f"saved design whose rebuilt bodies differ on {new}",
             "refused": f"right on {old}, refused on {new}", "slower": f"right on both, {new} more than twice as slow",
             CHANGED: f"changed behaviour: {old} refuses or reduces as the case asks, {new} builds the whole round",
             LOST: f"refused on {new}, built on {old} but for another check", CRASHES: f"crashes on {new}, not right on {old} either",
             FELL_BACK: f"{new} handed work back to the old kernel", REWORDED: f"a refusal was expected, but {new} refuses at another step or doesn't support it",
             NOT_CHOSEN: f"{new} doesn't follow the rule we chose",
             OTHER: f"built on {new}, but another check fails (smoothness, a reading, the proved mesh)", SHARP: f"built on {new} without a message, with a sharp edge along a round", UNDECIDED: f"no measure is off, but {new}'s own check can't decide",
             BUILT: f"{new} builds it, a refusal was expected", DIFFERS: "passes the same checks on both, but volume, area, bodies or centre differ", "wrong on both": "not the expected shape on either: check the expected value first", "refused on both": "refused on both",
             "refused, wrong before": f"refused on {new}, wrong on {old}", "not run": "the case itself could not be read"}
    if only:
        words.update({"as good": "rebuilds the same on both, and not slower", "better": f"rebuilds without an error only on {new}", "refused": f"rebuilds on {old}, a step fails or is refused on {new}",
                      "slower": f"rebuilds the same on both, {new} more than twice as slow"})
    usual = collections.Counter(r["finding"] for r in rows if r["common"])
    out += [f"| {w} | {n[k]:,} |" + ("" if only else f" {usual[k]:,} |") for k, w in words.items() if n[k]]
    outdated = [f"`{r['case']}` ({new}: {r['new']['verdict']})" for r in rows if r.get("outdated")]
    if outdated:
        out += ["", "Our case is outdated, graded by the volume of the whole round: " + ", ".join(outdated)]
    opened = [r["case"] for r in rows if r["mesh_opened"]]
    if opened:
        out += ["", f"The proved mesh is open or missing on {new} only: " + ", ".join(f"`{c}`" for c in opened[:40])]
    both = [r for r in rows if r["old"]["verdict"] == r["new"]["verdict"] == RIGHT and r["old"]["seconds"] and r["new"]["seconds"]]
    if both:
        a, b = (sum(r[k]["seconds"] for r in both) for k in ("old", "new"))
        ratios = sorted(r["new"]["seconds"] / r["old"]["seconds"] for r in both)
        out += ["", f"**Time**, over the {len(both):,} {part}s {'that rebuild without an error' if only else 'right'} on both: {old} {a:.1f} s, {new} {b:.1f} s in all. The middle {part} takes {ratios[len(ratios) // 2]:.2f} times as long on {new}.{' These are saved designs, most of them made for an old fault, not everyday parts.' if only else ''}"]
    if worse and not only:
        groups = collections.defaultdict(collections.Counter)
        size = collections.Counter(r["group"] for r in rows)
        for r in worse:
            groups[r["group"]][r["finding"]] += 1
            groups[r["group"]]["slow"] += is_slower(r)
        out += ["", "## By kind of part", "", "| Kind | Parts | Wrong or different | Refused | Slower |", "|---|---|---|---|---|"]
        out += [f"| {g} | {size[g]} | {c['wrong shape'] + c[SHARP] + c[OPENS_DIFFERENTLY]} | {c['refused'] + c[LOST] + c[CRASHES]} | {c['slow']} |" for g, c in sorted(groups.items(), key=lambda x: (-sum(x[1].values()), x[0]))]
    if beside:
        out += ["", "## Slower, and listed under another finding too", ""]
        out += [f"- `{r['case']}` ({r['finding']}): {r['old']['seconds']:.2f} s, now {r['new']['seconds']:.2f} s" for r in beside]
    rules = [r for r in rows if bool(r["old"].get("other_rule")) != bool(r["new"].get("other_rule"))]
    if rules:
        out += ["", "## Two rules, both accepted, and the builds follow different ones", ""]
        out += [f"- `{r['case']}` ({r['finding']}): volume {r['old']['volume_mm3']:.9g} on {old}, {r['new']['volume_mm3']:.9g} on {new}" for r in rules]
    left = [r for r in rows if r.get("left_out")]
    if left:
        out += ["", "## Another result when a setting is left out", "", "Graded with the setting named on both builds. With the case as it is:", ""]
        for r in left:
            setting = ", ".join(f"{k}: {v}" for k, v in r["left_out"]["setting"].items())
            line = f"- `{r['case']}` (without `{setting}`): volume " + ", ".join(f"{v:.9g} on {n}" if v is not None else f"none on {n}" for v, n in zip(r["left_out"]["volumes"], names))
            right, what = LEFT_OUT[r["case"].rsplit("/", 1)[-1]]
            line += f"; worked out by hand {right:.9g}" if right else "; not worked out by hand"
            volumes = r["left_out"]["volumes"]
            # Blame the old build only where the new one is shown to be right, or where the old one says itself what it left out.
            faulty = differ((volumes[0], right)) and not differ((volumes[1], right)) if right else differ(volumes)
            out.append(f"{line}. {old} {what}." if faulty else line)
    for k, title in (("wrong shape", "Wrong without a message"), (SHARP, "A sharp edge along a round"), (OPENS_DIFFERENTLY, "Saved designs that come out differently"), ("refused", f"Refused, {'rebuilt' if only else 'right'} on {old}"), (LOST, f"Refused, built on {old} but for another check"), (CRASHES, f"Crashes, not right on {old} either"), (FELL_BACK, "Fell back to the old kernel"),
                     ("slower", "Slower"), (NOT_CHOSEN, "Differs from the rule we chose"), (CHANGED, "Changed behaviour"), (OTHER, "Built, but another check fails"), (REWORDED, "Refused as expected, but at another step or as not supported"), (UNDECIDED, "The kernel's check can't decide"), (BUILT, "Built where a refusal was expected"), (DIFFERS, "Measures differ, same checks passed on both"), ("wrong on both", "Not as expected on both")):
        some = [r for r in rows if r["finding"] == k]
        if some:
            out += ["", f"## {title}", ""]
        for r in some[:200]:
            a, b = r["old"], r["new"]
            if k == "slower":
                what = f"{a['seconds']:.2f} s, now {b['seconds']:.2f} s"
            elif k == NOT_CHOSEN:
                what = "built, chosen: refused" if b["verdict"] == BUILT else f"volume {short(b['volume_mm3'])}, chosen: {short(r['worked_out_mm3'])}"
            elif k == CHANGED:
                what = f"{old}: {'refused' if a['volume_mm3'] is None else 'volume ' + short(a['volume_mm3'])}, {new}: volume {short(b['volume_mm3'])}"
            elif k == DIFFERS:
                what = f"{b['moved']}, expected volume {short(r['worked_out_mm3'])}"
            else:
                what = smoothness(r) or b["why"].replace("\n", " ")[:260]
            out.append(f"- `{r['case']}`{' (common)' if r['common'] else ''}: {what}")
        if len(some) > 200:
            out.append(f"- and {len(some) - 200} more, in results.jsonl")
    fell = sum(1 for r in rows if r["new"].get("fallbacks"))
    out += ["", "## Which kernel answered", "", f"- Parts for which {new} reports work handed back to the old kernel: {fell:,}"]
    for side, name in (("old", old), ("new", new)):
        named = [r for r in rows if r["group"] != DESIGNS]
        kernels = collections.Counter(r[side].get("kernel") or f"none named ({r[side]['verdict']})" for r in named)
        kernels.update({"saved designs, which name none": len(rows) - len(named)} if len(named) < len(rows) else {})
        sized = sum(1 for r in rows if r[side].get("volume_mm3") is not None)
        out.append(f"- {name}: " + ", ".join(f"{k} {c:,}" for k, c in kernels.most_common()) + f"; a volume measured in {sized:,} of {len(rows):,}")
    return "\n".join(out) + "\n", bool(worse)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--old")
    p.add_argument("--new")
    p.add_argument("--names", nargs=2, default=["solidcore", "scx"])
    p.add_argument("--out", required=True)
    p.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 2))
    p.add_argument("--timeout", type=float, default=120)
    p.add_argument("--regrade", metavar="RESULTS.jsonl", help="grade the stored answers again, without running anything")
    p.add_argument("cases", nargs="*")
    a = p.parse_args()
    if a.regrade:
        return written([regrade(json.loads(line)) for line in open(a.regrade, encoding="utf-8")], a)
    if not a.old or not a.new:
        p.error("--old and --new name the two builds")
    cases = cases_in(a.cases)
    if not cases:
        sys.exit("no case found: a case is a folder with recipe.json and expected.json")
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    for cli in (a.old, a.new):
        (run_design if cases[0].suffix == ".sc" else run)(cli, cases[0], a.timeout)  # Not counted: reads the program from the disk.
    rows = []
    with ThreadPoolExecutor(a.jobs) as pool, open(out / "results.jsonl", "w", encoding="utf-8") as f:
        for r in pool.map(lambda c: one(c, (a.old, a.new), a.timeout), cases):
            rows.append(r)
            f.write(json.dumps(r) + "\n")
            f.flush()
    # A time-out may be the busy machine's: those parts once more, one at a time.
    late = [i for i, r in enumerate(rows) if LATE in (r["old"]["verdict"], r["new"]["verdict"])]
    for i in late:
        rows[i] = one(Path(rows[i]["path"]), (a.old, a.new), a.timeout)
    return written(rows, a)


def written(rows, a):
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    (out / "results.jsonl").write_text("".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8")
    text, worse = report(rows, a.names)
    (out / "report.md").write_text(text, encoding="utf-8")
    print(text)
    return 1 if worse else 0


if __name__ == "__main__":
    sys.exit(main())
