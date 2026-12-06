"""Import synthetic IFC, STEP and STL files with SolidCraft and independently check the IFC exports."""

import argparse
import csv
import json
import math
import subprocess
import sys
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
from functools import lru_cache
from pathlib import Path

import ifcopenshell as ifc
import ifcopenshell.geom as geom
import ifcopenshell.util.element as element
import ifcopenshell.util.geolocation as geo
import ifcopenshell.util.shape as shape
import ifcopenshell.util.unit as unit
import ifcopenshell.validate as validator
import numpy as np

REPO = Path(__file__).resolve().parents[2]
VERSIONS = {"ifc2x3": "IFC2X3", "ifc4": "IFC4", "ifc4x3": "IFC4X3_ADD2"}
# Reference volumes and bounds from tests/step-conformance (mm and mm3).
CYL = ([-10, -10, 0, 10, 10, 30], math.pi * 3000, 1)
REF = {
    "cylinder": CYL,
    "cylinder_inch": CYL,
    "cylinder_twice": ([-10, -10, 0, 90, 10, 30], math.pi * 6000, 2),
    "cylinder_placed": ([31.835, -33.165, 1.835, 65.485, 0.485, 35.485], math.pi * 3000, 1),
    "cone_point": (CYL[0], math.pi * 1000, 1),
    "dome": ([-20, -20, 0, 20, 20, 20], 16755.161, 1),
    "washer": ([-20, -20, 0, 20, 20, 3], 3534.292, 1),
    "tetra": ([0, 0, 0, 20, 30, 40], 4000, 1),
    "open-sheet": ([10, 20, 30, 30, 55, 30], None, 1),
}


def cases(inputs):
    cases = []
    for path in sorted(inputs.glob("*.ifc")):
        for mode in ("mesh", "brep"):
            cases.append((path, mode))
    for path in sorted(inputs.glob("*.stl")):
        cases.append((path, "native"))
    for name in REF.keys() - {"tetra", "open-sheet"}:
        cases.append((REPO / "tests/step-conformance" / (name + ".step"), "native"))
    return sorted(cases)


def export(base, cli):
    out = base / "exports"
    out.mkdir()
    rows = []
    for source, mode in cases(base / "inputs"):
        versions = [(v, "", {}) for v in VERSIONS]
        if source.stem == "cylinder":
            versions += [("ifc2x3", "-" + q, {"quality": q}) for q in ["fine", "finest"]]
            versions.append(("ifc2x3", "-chord", {"chord": 0.2}))
        commands = [
            {
                "command": "doc.open",
                "params": {"path": str(source), **({"representation": mode} if mode == "brep" else {})},
            }
        ]
        group = []
        for v, suffix, options in versions:
            path = out / f"sc-rt-{source.stem}-{mode}-{v}{suffix}.ifc"
            commands.append(
                {
                    "command": "file.export",
                    "params": {"path": str(path), "format": ("ifc" if v == "ifc4" else v), **options},
                }
            )
            group.append({"source": str(source), "mode": mode, "schema": v, "file": str(path), "options": options})
        p = subprocess.run(
            [cli, "run", "-", "--results"],
            input=json.dumps({"commands": commands}),
            capture_output=True,
            encoding="utf-8",
            timeout=300,
        )
        if p.returncode:
            print(source.name, mode, "CLI ERROR:", p.stderr[-1200:], flush=True)
        result = json.loads(p.stdout) if p.stdout.strip() else []
        if isinstance(result, dict):
            result = result.get("results", [])
        for idx, r in enumerate(group, 1):
            r["open"] = result[0] if result else {}
            if p.returncode or idx >= len(result) or not Path(r["file"]).is_file():
                r["export_error"] = p.stderr.strip() or f"CLI exit {p.returncode}; incomplete export"
            else:
                r["export_reply"] = result[idx]
        rows.extend(group)
        print("Export", source.name, mode, sum("export_reply" in r for r in group), "/", len(group), flush=True)
        (base / "manifest.json").write_text(json.dumps(rows, indent=2), encoding="utf-8")


def validation(p):
    log = validator.json_logger()
    validator.validate(str(p), log, express_rules=True)
    return [
        {"rule": d.get("attribute"), "instance": str(d.get("instance", ""))[:130], "message": d["message"]}
        for d in log.statements
    ]


def products(f):
    return {p.GlobalId: p for p in f.by_type("IfcElement") if not p.is_a("IfcOpeningElement")}


def checked_rule_attributes(f):
    """Only the QTY001 measurement-method and IFC102 storey-elevation scenarios."""
    for q in f.by_type("IfcElementQuantity"):
        if (q.Name or "").startswith("Qto_") and q.MethodOfMeasurement != "BaseQuantities":
            yield f"QTY001 {q.Name} #{q.id()}: MethodOfMeasurement={q.MethodOfMeasurement!r}"
    if f.schema == "IFC4X3":
        for st in f.by_type("IfcBuildingStorey"):
            if st.Elevation is not None:
                yield f"IFC102 {st.Name} #{st.id()}: Elevation={st.Elevation}"


def metrics(obj):
    s = geom.settings()
    s.set("use-world-coords", True)
    s.set("mesher-linear-deflection", 0.00005)
    s.set("mesher-angular-deflection", 0.08)
    m = geom.create_shape(s, obj)
    v = shape.get_vertices(m.geometry)
    t = shape.get_faces(m.geometry)
    if not len(v) or not len(t):
        raise ValueError(f"{obj.Name}: no triangles")
    _, ids = np.unique(v.round(8), axis=0, return_inverse=True)
    topology = ids[t]
    edges = Counter((int(a), int(b)) for face in topology for a, b in zip(face, np.roll(face, -1)))
    closed = all(a != b and count == 1 and edges[b, a] == 1 for (a, b), count in edges.items())
    centre = v.mean(axis=0)
    a, b, c = (v[t[:, j]] - centre for j in range(3))
    volume = abs(np.einsum("ij,ij->i", a, np.cross(b, c)).sum() / 6)
    return np.r_[v.min(axis=0), v.max(axis=0)], shape.get_area(m.geometry), volume, closed


@lru_cache(maxsize=4)
def source_data(path):
    f = ifc.open(str(path))
    return f, {gid: metrics(o) for gid, o in products(f).items()}


def qvolume(f, obj):
    q = element.get_psets(obj).get("Qto_WallBaseQuantities", {})
    return q["NetVolume"] * unit.calculate_unit_scale(f, "VOLUMEUNIT") if "NetVolume" in q else None


def verify(row):
    row = dict(row)
    faults, notes = [], []
    row.update(faults=faults, class_changes=notes)
    if "export_error" in row:
        faults.append("export: " + row["export_error"])
        return row
    src, p = Path(row["source"]), Path(row["file"])

    def check(ok, text):
        if not ok:
            faults.append(text)

    try:
        row["schema_issues"] = validation(p)
        f = ifc.open(str(p))
        faults.extend(checked_rule_attributes(f))
        check(f.schema_identifier.upper() == VERSIONS[row["schema"]], f"wrong schema: {f.schema_identifier}")
        ps = products(f)
        shapes = f.by_type("IfcShapeRepresentation")
        ctx = f.by_type("IfcGeometricRepresentationSubContext")
        roots = f.by_type("IfcGeometricRepresentationContext", include_subtypes=False)
        check(
            bool(shapes)
            and len(ctx) == 1
            and len(roots) == 1
            and ctx[0].ParentContext == roots[0]
            and roots[0] in f.by_type("IfcProject")[0].RepresentationContexts
            and ctx[0].ContextIdentifier == "Body"
            and ctx[0].TargetView == "MODEL_VIEW"
            and all(r.ContextOfItems == ctx[0] for r in shapes),
            "Body context",
        )
        row["representations"] = dict(Counter(i.is_a() for r in shapes for i in r.Items))
        if src.suffix == ".step" and row["schema"] != "ifc2x3":
            check(
                set(row["representations"]) == {"IfcAdvancedBrep"},
                "native STEP solid did not retain its advanced B-rep",
            )
        row["elements"] = len(ps)
        meshes = {}
        for gid, o in ps.items():
            try:
                meshes[gid] = metrics(o)
            except (RuntimeError, ValueError) as err:
                faults.append(f"geometry {o.Name}: {err}")
        if src.suffix == ".ifc":
            orig, before = source_data(src)
            old = products(orig)
            check(set(old) == set(ps), "element GlobalIds/count")
            for kind in ("IfcProject", "IfcSite", "IfcBuilding", "IfcBuildingStorey", "IfcOpeningElement"):
                check(
                    {(x.GlobalId, x.Name) for x in orig.by_type(kind)}
                    == {(x.GlobalId, x.Name) for x in f.by_type(kind)},
                    kind + " identity/name",
                )

            def openings(file):
                return {
                    (r.RelatingBuildingElement.GlobalId, r.RelatedOpeningElement.GlobalId)
                    for r in file.by_type("IfcRelVoidsElement")
                }

            check(openings(f) == openings(orig), "opening relationships")
            for gid in sorted(old.keys() & ps.keys()):
                a, b = old[gid], ps[gid]
                check(a.Name == b.Name, f"name {a.Name}")
                if a.is_a() != b.is_a():
                    notes.append(f"{a.is_a()} -> {b.is_a()}")
                # Export keeps a class the target schema holds. IFC2X3 has no IfcFurniture or IfcDuctSegment,
                # and its IfcReinforcingBar needs a diameter and a section area, which only the IFC2X3 fixture
                # gives; the others are written with the family mapping there.
                expected = a.is_a()
                if row["schema"] == "ifc2x3":
                    expected = {"IfcFurniture": "IfcFurnishingElement", "IfcDuctSegment": "IfcDistributionElement"}.get(
                        expected, expected
                    )
                    if expected == "IfcReinforcingBar" and None in (a.NominalDiameter, a.CrossSectionArea):
                        expected = "IfcBuildingElementProxy"
                check(b.is_a() == expected, f"class {a.Name} {a.is_a()} -> {b.is_a()}")
                for extract, what in [(element.get_container, "storey"), (element.get_material, "material")]:
                    va, vb = extract(a), extract(b)
                    check((va.Name if va else None) == (vb.Name if vb else None), f"{what} {a.Name}")

                def props(o):
                    return {k: v for k, v in element.get_psets(o).get("QA_Fixture", {}).items() if k != "id"}

                check(props(a) == props(b), f"properties {a.Name}")
                qa, qb = qvolume(orig, a), qvolume(f, b)
                check(
                    qa == qb or qa is not None and qb is not None and math.isclose(qa, qb, rel_tol=1e-8),
                    f"quantity {a.Name}: {qa} -> {qb}",
                )
                if gid in meshes:
                    u, v = before[gid], meshes[gid]
                    check(np.max(np.abs(u[0] - v[0])) <= 1e-4, f"bounds {a.Name}")
                    check(math.isclose(u[1], v[1], rel_tol=0.01), f"area {a.Name}: {u[1]:.6g} -> {v[1]:.6g}")
                    check(u[3] == v[3], f"closed/open {a.Name}: {u[3]} -> {v[3]}")
                    if u[3]:
                        check(math.isclose(u[2], v[2], rel_tol=0.01), f"volume {a.Name}: {u[2]:.6g} -> {v[2]:.6g}")
            if src.stem == "mixed":
                for xyz in ((0.0, 0.0, 0.0), (1000.0, 2000.0, 3000.0)):
                    prev = np.array(geo.auto_xyz2enh(orig, *xyz))
                    now = np.array(geo.auto_xyz2enh(f, *xyz))
                    check(
                        np.allclose(prev, now, atol=1e-4, rtol=0),
                        f"map coordinates {xyz}: {prev.tolist()} -> {now.tolist()}",
                    )
        else:
            box, vol, count = REF[src.stem]
            check(len(ps) == count, f"body count {len(ps)} != {count}")
            if meshes:
                bounds = np.array([v[0] * 1000 for v in meshes.values()])
                got = np.r_[bounds[:, :3].min(axis=0), bounds[:, 3:].max(axis=0)]
                check(np.max(np.abs(got - box)) <= 0.1, f"bounds mm {got.round(3).tolist()} != {box}")
                check(all(m[3] == (vol is not None) for m in meshes.values()), "open/closed mismatch")
                if vol is not None:
                    got = sum(v[2] for v in meshes.values()) * 1e9
                    check(math.isclose(got, vol, rel_tol=0.01), f"volume mm3 {got:.4f} != {vol:.4f}")
                else:
                    check(abs(sum(v[1] for v in meshes.values()) * 1e6 - 700) < 0.01, "sheet area != 700 mm2")
    except (RuntimeError, ValueError, KeyError, IndexError, TypeError, AttributeError) as err:
        faults.append(f"check incomplete: {type(err).__name__}: {err}")
    return row


def validate(base):
    rows = json.loads((base / "manifest.json").read_text(encoding="utf-8"))
    result = []
    with ProcessPoolExecutor(max_workers=3) as pool:
        for r in pool.map(verify, rows):
            result.append(r)
            print(Path(r["file"]).name, len(r.get("schema_issues", [])), r["faults"][:2], flush=True)
            (base / "results.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
    with (base / "results.csv").open("w", encoding="utf-8-sig", newline="") as file:
        w = csv.writer(file)
        w.writerow(
            [
                "source",
                "mode",
                "schema",
                "output",
                "export",
                "EXPRESS issues",
                "geometry and data findings",
                "representation items",
                "class downgrades",
                "import warnings",
                "export warnings",
            ]
        )
        for r in result:
            w.writerow(
                [
                    Path(r["source"]).name,
                    r["mode"],
                    r["schema"],
                    Path(r["file"]).name,
                    r.get("export_error", "OK"),
                    len(r["schema_issues"]) if "schema_issues" in r else "NOT CHECKED",
                    " | ".join(r["faults"]),
                    r.get("representations"),
                    "; ".join(r["class_changes"]),
                    " | ".join(r["open"].get("warnings", [])),
                    " | ".join(r.get("export_reply", {}).get("warnings", [])),
                ]
            )
    return sum(bool(r["faults"] or r.get("schema_issues") or "export_error" in r) for r in result)


def main():
    from fixtures import generate

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True, help="SolidCraft CLI executable to test")
    parser.add_argument(
        "--out", type=Path, required=True, help="new directory for inputs, exports and machine-readable reports"
    )
    args = parser.parse_args()
    cli, base = args.cli.resolve(), args.out.resolve()
    if not cli.is_file() or base.exists():
        parser.error("--cli must be a file and --out must not already exist")
    base.mkdir(parents=True)
    generate(base / "inputs")
    for p in sorted((base / "inputs").glob("*.ifc")):
        issues = validation(p)
        if issues:
            raise ValueError(f"{p.name}: input fixture failed independent schema validation: {issues}")
    export(base, cli)
    failures = validate(base)
    print(f"{failures} outputs with schema or round-trip findings; see {base / 'results.csv'}")
    return int(failures != 0)


if __name__ == "__main__":
    sys.exit(main())
