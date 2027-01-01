"""Fuse the double circle of an immersed Klein bottle in radial sections.

Use the SolidCore klein_wall example to generate the regularized surfaces.
Stitch each boundary as a separate solid, then remove the inner passage.
"""
import argparse
import json
import math
import os
from pathlib import Path
import subprocess

from runtime_demo import save


def measure(doc, folder, label):
    report = doc.call("inspect.measure")
    save(folder / f"{label}.json", report)
    for b in report["bodies"]:
        print(label, b["name"], b["closed"], b["volume_mm3"], b["kernel"], b["notes"], flush=True)
    return report["bodies"]


def verify(body, expected, shells):
    if (not body["closed"] or body["kernel"]["shells"] != shells or body["notes"]
            or not math.isclose(body["volume_mm3"], expected, rel_tol=0.0001)):
        raise ValueError((expected, body))


def check_body(doc, folder, label):
    result = doc.call("inspect.check_body")
    save(folder / f"{label}Check.json", result)
    if not result["complete"] or result["verdict"] != "sound":
        raise ValueError(result)


def boundary(doc, folder, name, data):
    sheets = []
    for i, net in enumerate(data["nets"]):
        sheet = f"{name}{i}"
        result = doc.call("surface.from_net", net=net, name="Make"+sheet, body_name=sheet)
        if result.get("warning"):
            raise ValueError(result)
        sheets.append(sheet)
        print(sheet, end=" ", flush=True)
    result = doc.call("surface.stitch", bodies=sheets, name="Join"+name)
    print(result, flush=True)
    stitched = result["changed_bodies"] + result["created_bodies"]
    body, = [b for b in measure(doc, folder, name) if b["name"] in stitched]
    verify(body, data["volume_mm3"], 1)
    return body["name"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory")
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--generator", type=Path, required=True)
    parser.add_argument("--audit", action="store_true", help="also reimport and check both exchange formats")
    args = parser.parse_args()
    cli = str(args.cli.resolve(strict=True))
    os.environ.update(SOLIDCRAFT_CLI=cli, SOLIDCRAFT_NO_DOWNLOAD="1")
    import solidcraft as sc

    data = json.loads(subprocess.check_output([args.generator.resolve(strict=True)]))
    expected = data["outer"]["volume_mm3"] - data["passage"]["volume_mm3"]
    folder = args.output.resolve()
    folder.mkdir(parents=True)
    save(folder / "Source.json", dict(source=data["source"], section_thickness_mm=data["section_thickness_mm"],
                                      expected_mm3=expected))
    opts = dict(cli=cli, allow_paths=[str(folder)])
    design = folder / "KleinWall.sc"
    with sc.headless(**opts) as doc:
        outer = boundary(doc, folder, "Outer", data["outer"])
        inner = boundary(doc, folder, "Passage", data["passage"])
        result = doc.call("solid.combine", target=outer, tools=[inner], operation="cut",
                          keep_tools=False, name="Hollow")
        # SolidCraft reports the intentional sealed cavity here.
        print(result, flush=True)
        save(folder / "Hollow.json", result)
        body, = measure(doc, folder, "KleinWall")
        verify(body, expected, 2)
        doc.call("file.save_as", path=str(design))
    with sc.headless(design=str(design), **opts) as doc:
        reopened, = measure(doc, folder, "Reopened")
        verify(reopened, expected, 2)
        if reopened["kernel"] != body["kernel"]:
            raise ValueError("Topology changed")
        check_body(doc, folder, "KleinWall")
        for ext in ("stl", "step", "igs"):
            dest = design.with_suffix("." + ext)
            result = doc.call("file.export", path=str(dest))
            print(dest, result, flush=True)
            if result.get("warnings") or dest.stat().st_size == 0:
                raise ValueError(result)
        # Open the passage at both ends of one quadrant in a separate design.
        doc.cmd.solid.box(corner=[0, -6, -3], length=6, width=6, height=6,
                          operation="cut", targets=[outer], name="QuarterCut")
        section, = measure(doc, folder, "Cutaway")
        verify(section, 0.75 * expected, 1)
        check_body(doc, folder, "Cutaway")
        doc.call("file.save_as", path=str(folder / "Cutaway.sc"))

    from check_stl import check
    save(folder / "STLCheck.json", check(design.with_suffix(".stl"), expected, 0, shells=2))
    if args.audit:
        for ext in ("step", "igs"):
            with sc.headless(**opts) as doc:
                info = doc.call("file.insert_step", path=str(design.with_suffix("."+ext)), flatten=True)
                imported, = measure(doc, folder, ext)
                verify(imported, expected, 2)
                if info.get("warnings") or imported["kernel"] != body["kernel"]:
                    raise ValueError(info)
                check_body(doc, folder, ext)


if __name__ == "__main__":
    main()
