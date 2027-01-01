"""Check a single SolidCraft headless run, including the actual exchange bytes."""
import argparse
import json
import math
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from check_iges import audit, require
from check_stl import check, check_records
from print_iges import read_print
from radial import certify, correspondence
from reference import reference
from showcase import CASES, params, write_json


def step_nets(path):
    """Read the AP242 subset written for these unit-weight rectangular faces."""
    text = path.read_text(encoding="ascii")
    require("FILE_SCHEMA(('AP242_" in text and "SI_UNIT(.MILLI.,.METRE.)" in text, "STEP units/schema")
    require("MAPPED_ITEM(" not in text and "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(" not in text,
            "unexpected placement")
    records = {}
    for line in text.splitlines():
        if line.startswith("#"):
            key, value = line[:-1].split("=", 1)
            require(key not in records and line.endswith(";"), line[:60])
            records[key] = value
    solid, = (v for v in records.values() if v.startswith("MANIFOLD_SOLID_BREP("))
    shell = records[solid.rsplit(",", 1)[1][:-1]]
    require(shell.startswith("CLOSED_SHELL("), "expected one closed shell")
    result = []
    for name in re.findall(r"#\d+", shell):
        face = records[name]
        require(face.startswith("ADVANCED_FACE(") and face.endswith(",.T.)"), name)
        source = records[face.rsplit(",", 2)[1]]
        prefix = "B_SPLINE_SURFACE_WITH_KNOTS('',3,3,(("
        require(source.startswith(prefix), source[:60])
        raw, suffix = source[len(prefix):].split(")),.UNSPECIFIED.,.F.,.F.,.U.,(")
        rows = []
        for row in raw.split("),("):
            points = []
            for key in row.split(","):
                point = records[key]
                require(point.startswith("CARTESIAN_POINT('',(") and point.endswith("))"), key)
                x, y, z = map(float, point.split("',(")[1][:-2].split(","))
                points.append((x,y,z))
            rows.append(points)
        mu, mv, u, v = suffix.removesuffix("),.UNSPECIFIED.)").split("),(")

        def knots(multiplicities, values):
            pairs = zip(map(int, multiplicities.split(",")), map(float, values.split(",")), strict=True)
            out = []
            for count, knot in pairs:
                require(count in (2, 4), "unexpected knot multiplicity")
                out.extend([knot]*count)
            return out
        result.append((knots(mu, u), knots(mv, v), rows))
    return result


def compare(actual, fitted):
    """With identical knots and unit weights, positive basis functions sum
    to one. The largest control displacement bounds both parametric images.
    Compare parsed numbers in binary64, without assuming file face order."""
    pending = list(fitted)
    largest = 0.
    for u, v, grid in actual:
        # The first corner is unique within the torus grid. On a sphere
        # several faces can share it, so match all four corners.
        def score(candidate):
            net = candidate[2]
            return max(math.dist(grid[i][j], net[i][j]) for i in (0,-1) for j in (0,-1))
        best = min(pending, key=score)
        pending.remove(best)
        require(u == best[0] and v == best[1], "knot mismatch")
        for a, b in zip(grid, best[2], strict=True):
            for x, y in zip(a, b, strict=True):
                delta = math.dist(x, y)
                require(math.isfinite(delta) and delta <= 1e-7, ("control displacement", delta))
                largest = max(largest, delta)
    require(not pending, "missing faces")
    return largest


def print_comparison(folder):
    case = folder.name
    major = CASES[case][0] if case.startswith("T") else 0
    results = {}
    for ext in ("stl", "3mf"):
        path = folder / f"{case}.{ext}"
        data = certify(path, major)
        errors = correspondence(path, case, CASES[case])
        require(max(errors.values()) <= 0.05, (case, ext, errors))
        results[ext] = dict(**data, sampled=errors)
    write_json(folder / "radial.json", results)
    return results


def verify(folder, controls, operations):
    case = folder.name
    ring = case.startswith("T")
    chi = 0 if ring else 2
    volume = reference(case, CASES[case])
    recipe = json.dumps(params(case)["recipe"])
    for ext in ("sc", "igs", "step", "stl", "3mf"):
        require((folder / f"{case}.{ext}").stat().st_size > 0, ext)
    nets = json.loads(subprocess.check_output([controls, recipe, "--controls"], timeout=120))
    iges = []
    report = audit(folder / f"{case}.igs", chi, surfaces=iges)
    report["max_iges_control_delta_mm"] = compare(iges, nets)
    report["max_step_control_delta_mm"] = compare(step_nets(folder / f"{case}.step"), nets)
    report["step_schema"] = "AP242"
    report["stl"] = check(folder / f"{case}.stl", volume, chi)
    model = folder / f"{case}.3mf"
    report["3mf"] = check_records(model, read_print(model), volume, chi)
    print_comparison(folder)
    report["fresh_imports"] = {}
    with tempfile.TemporaryDirectory(dir=folder) as temp:
        for ext in ("igs", "step"):
            shutil.copyfile(folder / f"{case}.{ext}", Path(temp) / f"model.{ext}")
            result = subprocess.run([operations, recipe, str(volume), ext], cwd=temp,
                                    check=True, capture_output=True, timeout=600, text=True)
            report["fresh_imports"][ext] = result.stdout.strip()
    write_json(folder / f"{case}.metrics.json", report)
    print(case, report["max_iges_control_delta_mm"], report["max_step_control_delta_mm"], flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("controls", type=Path)
    parser.add_argument("operations", type=Path)
    parser.add_argument("--case", choices=CASES)
    args = parser.parse_args()
    for name in ([args.case] if args.case else CASES):
        verify(args.root / name, args.controls.resolve(strict=True), args.operations.resolve(strict=True))
