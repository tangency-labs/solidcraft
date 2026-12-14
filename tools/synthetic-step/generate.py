#!/usr/bin/env python3
"""Generate the synthetic STEP corpus: parts written entity by entity from formulas.

    python3 generate.py OUT_DIR [--count N] [--seed S] [--only NAME ...]
    python3 generate.py OUT_DIR --tier TIER.toml     only the tier's files; exit 1 unless each
                                                     file's sha256 is the one the tier pins

writes OUT_DIR/step/<name>.step, OUT_DIR/truth.json (each body's closed-form values) and
OUT_DIR/manifest.toml (every file with its sha256; `dir` is relative to the manifest). The sweep is
deterministic: the same count and seed write the same bytes on any machine. Plain Python 3.11+,
standard library only.

Names are generated: `cr_<family>_<NNNN>` for a file and `<file>_bNN` for its bodies.
"""
from __future__ import annotations

import hashlib
import json
import math
import random
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from families import (bezier_edge_box, box_with_void, dome, open_sheet, plain_box, plate_with_holes,  # noqa: E402
                      revolve, spline_top_block)
from stepbuild import Step  # noqa: E402


# ---- the families and their parameter sweep -----------------------------------------------------
def shaft(rng, rational=False, quirk=None):
    """A stepped shaft: chamfered ends (cones), one or two shoulders, a rounded shoulder (torus)."""
    R0 = rng.choice([4, 5, 6, 8, 10, 12])
    R1 = R0 + rng.choice([2, 3, 4])
    L0, L1 = rng.choice([10, 15, 20, 30]), rng.choice([8, 12, 20])
    c, rr = 1.0, rng.choice([1.0, 1.5, 2.0])
    prof = [(0, 0), (R0 - c, 0), (R0, c), (R0, L0), (R1 - rr, L0), ("arc", R1 - rr, L0 + rr, True), (R1, L0 + rr),
            (R1, L0 + L1 - c), (R1 - c, L0 + L1), (0, L0 + L1)]
    return prof, dict(rational=rational, flip_rim=(2 if quirk == "rims_same_winding" else None))


def washer_like(rng, rational=False, quirk=None):
    """A disc with a cone into a boss: plane, cone, cylinder, torus round."""
    R = rng.choice([10, 15, 20, 25])
    H = rng.choice([3, 5, 8])
    rr = rng.choice([1.0, 2.0])
    prof = [(0, 0), (R, 0), (R, H - rr), ("arc", R - rr, H - rr, True), (R - rr, H), (R / 2 + 2, H), (R / 2, H + 2), (0, H + 2)]
    return prof, dict(rational=rational)


# One body per surface kind, each adding as few other kinds as it can (planes are not a kind).
ATOMS = {
    "planar_only": ("box", set()),
    "cylinder": ("plate1", {"cylinder"}),
    "cone": ("frustum", {"cone"}),
    "torus": ("rounded_cyl", {"torus", "cylinder"}),
    "sphere": ("dome", {"sphere", "cylinder"}),
    "bspline_surface": ("spline_top", {"bspline_surface"}),
    "bspline_curve": ("bezier_box", {"bspline_curve"}),
    "rational": ("rational_cyl", {"cylinder", "rational"}),
    "voids": ("void_box", {"voids"}),
    "open_shells": ("open_sheet", set()),
}


def atom_body(s: Step, atom: str, at, rng):
    if atom == "box":
        return plain_box(s, 20, 15, 10, at=at)
    if atom == "plate1":
        return plate_with_holes(s, 30, 30, 5, [(15, 15, 8)], at=at)
    if atom == "frustum":
        return revolve(s, [(0, 0), (10, 0), (6, 4), (0, 4)], at=at)
    if atom == "rounded_cyl":
        return revolve(s, [(0, 0), (10, 0), (10, 8), ("arc", 8, 8, True), (8, 10), (0, 10)], at=at)
    if atom == "dome":
        return dome(s, 8, 6, at=at)
    if atom == "spline_top":
        return spline_top_block(s, 20, 15, 10, at=at)
    if atom == "bezier_box":
        return bezier_edge_box(s, 20, 15, 10, at=at)
    if atom == "rational_cyl":
        return revolve(s, [(0, 0), (10, 0), (10, 8), (0, 8)], at=at, rational=True)
    if atom == "void_box":
        return box_with_void(s, 20, 20, 20, 8, at=at)
    if atom == "open_sheet":
        return open_sheet(s, 20, 15, 10, at=at)
    raise ValueError(atom)


def mix_atoms(kinds: list[str]) -> list[str] | None:
    """Atoms whose kinds together are exactly `kinds`, or None if this atom set can't make it."""
    want = set(kinds) - {"planar_only"}
    chosen = []
    for k in kinds:
        atom, adds = ATOMS[k]
        if not adds <= want | ({k} if k != "planar_only" else set()):
            return None
        chosen.append(atom)
    if "open_shells" in want and want == {"open_shells"}:
        chosen.append("box")
    return chosen


def build(case: dict) -> tuple[str, dict]:
    rng = random.Random(case["seed"])
    s = Step()
    solids, truths = [], []
    k = case["bodies"]
    for i in range(k):
        at = (60.0 * (i % 10), 60.0 * (i // 10), 0.0)
        fam = case["family"]
        if fam == "mix":
            for j, atom in enumerate(case["atoms"]):
                body, t = atom_body(s, atom, (at[0] + 25.0 * j, at[1], 0.0), rng)
                solids.append(body)
                truths.append({"atom": atom, **t})
            continue
        if fam in ("shaft", "washer"):
            prof, kw = (shaft if fam == "shaft" else washer_like)(rng, case.get("rational", False), case.get("quirk"))
            faces, t = revolve(s, prof, at=at, **kw)
        elif fam == "plate":
            n = case["holes"]
            L, W = 50.0, 40.0
            cols = max(1, int(math.ceil(math.sqrt(n * L / W))))
            rows = int(math.ceil(n / cols))
            d = min(L / cols, W / rows) * 0.5
            holes = [((j + 0.5) * L / cols, (q + 0.5) * W / rows, round(d, 3)) for q in range(rows) for j in range(cols)][:n]
            faces, t = plate_with_holes(s, L, W, rng.choice([4.0, 6.0, 10.0]), holes, at=at)
        elif fam == "spline_block":
            faces, t = spline_top_block(s, 40.0, 25.0, 12.0, bulge=case.get("bulge", 0.0), n=case.get("poles", 4), at=at,
                                        dollar_edges=case.get("quirk") == "edge_without_curve")
        else:
            raise ValueError(fam)
        solids.append(faces)
        truths.append(t)
    name = case["name"]
    names = [f"{name}_b{i + 1:02d}" for i in range(len(solids))]
    text = s.finish(None, uncertainty=case.get("uncertainty", 1e-6), name=name, solids=solids, body_names=names)
    for n_, t in zip(names, truths):
        t["name"] = n_
    return text, {"bodies": truths}


def grid(mixes: dict | None = None) -> list[dict]:
    """Families x options x body counts; then one multi-body file per surface-kind mix and per
    kind-count level in `mixes` (kind_mixes.json beside this script)."""
    g = []
    for fam, opts in [
        ("shaft", [{}, {"rational": True}, {"quirk": "rims_same_winding"}]),
        ("washer", [{}, {"rational": True}]),
        ("plate", [{"holes": h} for h in (1, 4, 30, 120, 600)]),
        ("spline_block", [{"poles": 4}, {"poles": 12, "bulge": 2.0}, {"poles": 40, "bulge": 1.0}, {"quirk": "edge_without_curve"}]),
    ]:
        for o in opts:
            for bodies in (1, 3):
                g.append({"family": fam, "bodies": bodies, **o})
    # Body-count and face-count levels: many small bodies, and dense multi-body files.
    for bodies in (12, 40, 120):
        g.append({"family": "shaft", "bodies": bodies})
    g.append({"family": "plate", "bodies": 12, "holes": 30})
    g.append({"family": "plate", "bodies": 10, "holes": 600})
    if mixes is None:
        p = HERE / "kind_mixes.json"
        mixes = json.loads(p.read_text()) if p.exists() else {"mixes": [], "counts": []}
    for kinds in mixes["mixes"]:
        atoms = mix_atoms(kinds)
        if atoms:
            g.append({"family": "mix", "bodies": 1, "atoms": atoms})
    for kind, n in mixes["counts"]:
        atoms = mix_atoms([kind]) or mix_atoms([kind, "cylinder"])
        if atoms:
            g.append({"family": "mix", "bodies": n, "atoms": atoms})
    return g


def cases(count: int | None = None, seed: int = 0) -> list[dict]:
    g = grid()
    out = []
    for i in range(len(g) if count is None else count):
        c = dict(g[i % len(g)])
        c["seed"] = seed + i
        c["name"] = f"cr_{c['family']}_{i:04d}"
        out.append(c)
    return out


def generate(out: Path, count: int | None = None, only: set[str] | None = None, seed: int = 0) -> dict:
    (out / "step").mkdir(parents=True, exist_ok=True)
    truth, lines = {}, ["# Synthetic STEP corpus: every file written entity by entity from formulas",
                        "# (tools/synthetic-step/generate.py). MIT OR Apache-2.0.", "",
                        "[[source]]", 'name = "synthetic"', 'dir = "step"',
                        'licence = "MIT OR Apache-2.0"', ""]
    total = 0
    for c in cases(count, seed=seed):
        if only and c["name"] not in only:
            continue
        text, t = build(c)
        p = out / "step" / f"{c['name']}.step"
        # Hashes are over the UTF-8 text with LF newlines above. Write bytes so
        # Windows does not translate those newlines to CRLF on disk.
        p.write_bytes(text.encode("utf-8"))
        total += len(text)
        truth[c["name"]] = {"case": {k: v for k, v in c.items() if k != "name"}, **t}
        lines += ["[[file]]", f'name = "{c["name"]}"', 'source = "synthetic"', f'path = "{p.name}"',
                  f'sha256 = "{hashlib.sha256(text.encode()).hexdigest()}"', ""]
    (out / "manifest.toml").write_bytes("\n".join(lines).encode("utf-8"))
    (out / "truth.json").write_bytes((json.dumps(truth, indent=1, sort_keys=True) + "\n").encode("utf-8"))
    return {"cases": len(truth), "bytes": total}


if __name__ == "__main__":
    args = sys.argv[1:]
    if not args or args[0].startswith("-"):
        sys.exit(__doc__)
    n = int(args[args.index("--count") + 1]) if "--count" in args else None
    seed = int(args[args.index("--seed") + 1]) if "--seed" in args else 0
    only = set(args[args.index("--only") + 1:]) if "--only" in args else None
    pinned = {}
    if "--tier" in args:
        import tomllib
        pinned = {f["name"]: f["sha256"] for f in tomllib.loads(Path(args[args.index("--tier") + 1]).read_text())["file"]}
        only = set(pinned)
    print(json.dumps(generate(Path(args[0]), n, only, seed=seed)))
    if pinned:
        made = {f.split('"')[1]: f.split('sha256 = "')[1].split('"')[0]
                for f in (Path(args[0]) / "manifest.toml").read_text().split("[[file]]")[1:]}
        wrong = sorted(k for k in pinned if made.get(k) != pinned[k])
        if wrong:
            sys.exit(f"{len(wrong)} file(s) differ from the tier: {', '.join(wrong[:10])}")
        print(f"{len(pinned)} files match the tier's sha256")
