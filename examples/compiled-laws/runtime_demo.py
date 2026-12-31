"""Create a fitted sheet, a stitched solid and a NACA 0012 extrusion.

Run with the locally built runtime_law example and SolidCraft CLI. Equations
are saved beside the designs. The designs themselves contain fitted features.
"""
import argparse
import json
import math
import os
from pathlib import Path
import subprocess


def save(path, value):
    with path.open("x", encoding="utf-8") as file:
        json.dump(value, file, allow_nan=False, indent=2)
        file.write("\n")


def evaluate(exe, folder, name, law):
    source = folder / (name + ".json")
    save(source, law)
    result = subprocess.run([str(exe)], input=source.read_bytes(), capture_output=True, check=False)
    if result.returncode:
        raise ValueError(result.stderr.decode(errors="replace"))
    return json.loads(result.stdout)


def verify(d, expected, path, rel_tol=0.001):
    report = d.call("inspect.measure")
    save(path, report)
    body, = report["bodies"]
    if (not body["closed"] or body["kernel"]["shells"] != 1 or body["notes"]
            or not math.isclose(body["volume_mm3"], expected, rel_tol=rel_tol)):
        raise ValueError((expected, body))
    print(path.stem, body["volume_mm3"], body["kernel"], flush=True)
    return body


def solid(sc, opts, folder, d, name, expected, audit):
    design = folder / (name + ".sc")
    original = verify(d, expected, folder / (name + ".measure.json"))
    d.call("file.save_as", path=str(design))
    with sc.headless(design=str(design), **opts) as reopened:
        body = verify(reopened, expected, folder / (name + ".reopened.json"))
        if original["kernel"] != body["kernel"]:
            raise ValueError("Topology changed on reopening")
        for ext in ("igs", "step", "stl"):
            dest = folder / (name + "." + ext)
            result = reopened.call("file.export", path=str(dest))
            save(folder / (name + "." + ext + ".json"), result)
            if result.get("warnings") or dest.stat().st_size == 0:
                raise ValueError(result)
    if audit:
        from check_stl import check
        save(folder / (name + ".mesh.json"), check(folder / (name + ".stl"), expected, 2))
        for ext in ("igs", "step"):
            with sc.headless(**opts) as session:
                path = folder / (name + "." + ext)
                info = session.call("file.insert_step", path=str(path), flatten=True)
                imported = verify(session, original["volume_mm3"], folder / (path.name + ".reopened.json"), 1e-6)
                if info.get("warnings") or imported["kernel"] != original["kernel"]:
                    raise ValueError(info)


def lid_case(sc, opts, folder, exe, bulge, audit):
    # Each equation gives one oriented face. The shared edges are determined
    # by the common dimensions, independently of any display tessellation.
    faces = {
        "Lid": ["40*u", "30*v", "10+16*A*u*(1-u)*v*(1-v)"],
        "Base": ["40*v", "30*u", "0"],
        "Front": ["40*u", "0", "10*v"],
        "Back": ["40*v", "30", "10*u"],
        "Left": ["0", "30*v", "10*u"],
        "Right": ["40", "30*u", "10*v"],
    }
    with sc.headless(**opts) as d:
        for name, coordinates in faces.items():
            parameters = [dict(name="A", value=bulge, bounds=[0, 5])] if name == "Lid" else []
            law = dict(kind="patch", coordinates=coordinates, u=[0, 1], v=[0, 1], parameters=parameters)
            net = evaluate(exe, folder, name, law)
            d.call("surface.from_net", net=net, name="Patch" + name, body_name=name)
            if name == "Lid":
                d.call("file.save_as", path=str(folder / "Lid.sc"))
        d.call("surface.stitch", bodies=list(faces), name="JoinFaces")
        volume = 1200 * (10 + 4 * bulge / 9)
        solid(sc, opts, folder, d, "LawBox", volume, audit)
    with sc.headless(design=str(folder / "Lid.sc"), **opts) as sheet:
        report = sheet.call("inspect.measure")
        save(folder / "Lid.reopened.json", report)
        face, = report["bodies"]
        if face["closed"] or face["kernel"] != dict(edges=4, vertices=4, shells=1, faces=1):
            raise ValueError(report)
    # Recompute just the lid from the saved law, preserving the downstream
    # Stitch. The edit is exercised in memory. Leave the saved model intact.
    with sc.headless(design=str(folder / "LawBox.sc"), **opts) as edited:
        law = json.loads((folder / "Lid.json").read_text(encoding="utf-8"))
        other = 1.0 if bulge != 1.0 else 3.0
        law["parameters"][0]["value"] = other
        net = evaluate(exe, folder, "Lid-edit", law)
        edited.cmd.timeline.redefine(feature="PatchLid", command="surface.from_net",
                                     params=dict(net=net, name="PatchLid", body_name="Lid"))
        changed = 1200 * (10 + 4 * other / 9)
        verify(edited, changed, folder / "LawBox.edited.json", 1e-9)
        edited.call("edit.undo")
        verify(edited, volume, folder / "LawBox.undone.json", 1e-9)
        edited.call("edit.redo")
        verify(edited, changed, folder / "LawBox.redone.json", 1e-9)


def aerofoil_case(sc, opts, folder, exe, audit):
    # The two branches share the leading edge. Use the standard finite
    # trailing gap and let the existing sketch command add its closing edge.
    arms = []
    for name, sign in (("Upper", 1), ("Lower", -1)):
        coords = ["t*t", "side*5*h*t*(0.2969+t*(-0.126+t*t*(-0.3516+t*t*(0.2843-0.1015*t*t))))"]
        params = [dict(name="side", value=sign, bounds=[sign, sign]),
                  dict(name="h", value=0.12, bounds=[0.01, 0.24])]
        law = dict(kind="curve", coordinates=coords, t=[0, 1], parameters=params)
        arms.append(evaluate(exe, folder, name, law))
    upper, lower = arms
    rows = [*reversed(upper), *lower[1:]]
    text = "NACA 0012\n" + "".join(f"{x:.12f} {y:.12f}\n" for x, y in rows)
    with sc.headless(**opts) as d:
        info = d.call("sketch.insert_airfoil", text=text, chord=100)
        save(folder / "NACA0012.sketch.json", info)
        if info["trailing_edge"] != "open" or not math.isclose(info["te_gap"], 0.252, abs_tol=1e-7):
            raise ValueError(info)
        d.call("sketch.finish")
        d.call("solid.extrude", distance=10)
        solid(sc, opts, folder, d, "NACA0012", 8221.0, audit)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--evaluator", required=True, type=Path)
    parser.add_argument("--cli", required=True, type=Path)
    parser.add_argument("--bulge", type=float, default=3.0)
    parser.add_argument("--audit", action="store_true", help="reimport both CAD formats and inspect STL topology")
    parser.add_argument("--case", choices=("lid", "aerofoil", "both"), default="both")
    args = parser.parse_args()
    exe = args.evaluator.resolve(strict=True)
    cli = args.cli.resolve(strict=True)
    os.environ.update(SOLIDCRAFT_CLI=str(cli), SOLIDCRAFT_NO_DOWNLOAD="1")
    import solidcraft as sc

    folder = args.output.resolve()
    folder.mkdir(parents=True)
    opts = dict(cli=str(cli), allow_paths=[str(folder)])
    if args.case != "aerofoil":
        lid_case(sc, opts, folder, exe, args.bulge, args.audit)
    if args.case != "lid":
        aerofoil_case(sc, opts, folder, exe, args.audit)


if __name__ == "__main__":
    main()
