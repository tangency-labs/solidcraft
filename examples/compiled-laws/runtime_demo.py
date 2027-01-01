"""Create a fitted sheet, a stitched solid and a NACA 0012 extrusion.

Run with the locally built runtime_law example and SolidCraft CLI. The lid
is an editable Law Patch. Its neighbours and the aerofoil use the external
evaluator, with their equations saved beside the designs.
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


def solid(sc, opts, folder, d, name, expected, audit, *, stl_options=None):
    design = folder / (name + ".sc")
    original = verify(d, expected, folder / (name + ".measure.json"))
    d.call("file.save_as", path=str(design))
    with sc.headless(design=str(design), **opts) as reopened:
        body = verify(reopened, expected, folder / (name + ".reopened.json"))
        if original["kernel"] != body["kernel"]:
            raise ValueError("Topology changed on reopening")
        for ext in ("igs", "step", "stl"):
            dest = folder / (name + "." + ext)
            options = stl_options if ext == "stl" and stl_options else {}
            result = reopened.call("file.export", path=str(dest), **options)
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


def lid_names(sheet):
    names = {}
    for kind, count in (("faces", 1), ("edges", 4)):
        items = sheet.call("model." + kind, body="Lid")[kind]
        keys = sorted(item["name"] for item in items)
        if len(set(keys)) != count or len(keys) != count or not all(keys):
            raise ValueError(items)
        names[kind] = keys
    return names


def lid_case(sc, opts, folder, exe, bulge, audit):
    # Each equation gives one oriented face. The shared edges are determined
    # by the common dimensions, independently of any display tessellation.
    lid = dict(version="graph.v1", u=[0, 40], v=[0, 30],
               height="10+A*u*(40-u)*v*(30-v)*0.000011111111111111112",
               parameters=[dict(name="A", value=bulge, bounds=[0, 5])])
    faces = {
        "Base": ["40*v", "30*u", "0"],
        "Front": ["40*u", "0", "10*v"],
        "Back": ["40*v", "30", "10*u"],
        "Left": ["0", "30*v", "10*u"],
        "Right": ["40", "30*u", "10*v"],
    }
    with sc.headless(**opts) as d:
        d.cmd.surface.law_patch(law=lid, name="PatchLid", body_name="Lid")
        names = lid_names(d)
        d.call("file.save_as", path=str(folder / "Lid.sc"))
        for name, coordinates in faces.items():
            law = dict(kind="patch", coordinates=coordinates, u=[0, 1], v=[0, 1], parameters=[])
            net = evaluate(exe, folder, name, law)
            d.call("surface.from_net", net=net, name="Patch" + name, body_name=name)
        d.call("surface.stitch", bodies=["Lid", *faces], name="JoinFaces")
        volume = 1200 * (10 + 4 * bulge / 9)
        solid(sc, opts, folder, d, "LawBox", volume, audit)
    other = 1.0 if bulge != 1.0 else 3.0

    def read_lid(doc):
        definition = doc.call("timeline.inspect", feature="PatchLid")["definition"]
        if "net" in definition or definition["law"] != lid:
            raise ValueError(definition)
        return definition["law"]

    def redefine(doc, law, amplitude):
        law["parameters"][0]["value"] = amplitude
        doc.cmd.timeline.redefine(feature="PatchLid", command="surface.law_patch",
                                  params=dict(law=law, name="PatchLid", body_name="Lid"))

    with sc.headless(design=str(folder / "Lid.sc"), **opts) as sheet:
        report = sheet.call("inspect.measure")
        save(folder / "Lid.reopened.json", report)
        face, = report["bodies"]
        if face["closed"] or face["kernel"] != dict(edges=4, vertices=4, shells=1, faces=1):
            raise ValueError(report)
        if lid_names(sheet) != names:
            raise ValueError("Sheet names changed on reopening")
        redefine(sheet, read_lid(sheet), other)
        if lid_names(sheet) != names:
            raise ValueError("Sheet names changed on editing")
        save(folder / "Lid.names.json", names)
    # Recompute just the lid from the saved law, preserving the downstream
    # Stitch. The edit is exercised in memory. Leave the saved model intact.
    with sc.headless(design=str(folder / "LawBox.sc"), **opts) as edited:
        try:
            redefine(edited, read_lid(edited), 6.0)
        except sc.SolidCraftError as error:
            if "coefficient" not in str(error):
                raise
        else:
            raise ValueError("Out-of-bounds edit was accepted")
        verify(edited, volume, folder / "LawBox.rejected.json", 1e-9)
        redefine(edited, read_lid(edited), other)
        changed = 1200 * (10 + 4 * other / 9)
        verify(edited, changed, folder / "LawBox.edited.json", 1e-9)
        edited.call("edit.undo")
        verify(edited, volume, folder / "LawBox.undone.json", 1e-9)
        edited.call("edit.redo")
        verify(edited, changed, folder / "LawBox.redone.json", 1e-9)

    if audit:
        # Remove a 10 x 10 pocket down to z=8. Over that square the mean
        # of 1-(x-20)^2/400 is 47/48 and that of 1-(y-15)^2/225 is 26/27.
        def pocket_volume(a):
            return 1200 * (10 + 4 * a / 9) - 100 * (2 + a * (47 / 48) * (26 / 27))

        with sc.headless(design=str(folder / "LawBox.sc"), **opts) as cut:
            body, = cut.call("inspect.measure")["bodies"]
            cut.cmd.solid.box(corner=[15, 10, 8], length=10, width=10, height=8,
                              operation="cut", targets=[body["name"]], name="TopPocket")
            before = verify(cut, pocket_volume(bulge), folder / "TopPocket.measure.json", 1e-9)
            cut.call("file.save_as", path=str(folder / "TopPocket.sc"))
        with sc.headless(design=str(folder / "TopPocket.sc"), **opts) as cut:
            reopened = verify(cut, pocket_volume(bulge), folder / "TopPocket.reopened.json", 1e-9)
            redefine(cut, read_lid(cut), other)
            after = verify(cut, pocket_volume(other), folder / "TopPocket.edited.json", 1e-9)
            for state in (before, reopened, after):
                if state["kernel"] != dict(edges=24, faces=11, shells=1, vertices=16):
                    raise ValueError(state)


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
