"""Author an open sheet from user equations. All coordinates are in mm.

The input is either a saved JSON definition or three expressions plus
explicit u and v bounds. Coefficients use --parameter NAME VALUE MIN MAX.
SolidCraft checks the fit and saves the expressions in the design.
"""
import argparse
import json
import os
from pathlib import Path

from runtime_demo import save


def set_coefficient(doc, feature, name, value):
    """Edit a saved feature using its own definition, including all limits."""
    law = doc.call("timeline.inspect", feature=feature)["definition"]["law"]
    binding, = [p for p in law["parameters"] if p["name"] == name]
    binding["value"] = value
    return doc.cmd.timeline.redefine(feature=feature, command="surface.law_patch", params=dict(law=law))


def read_definition(parser, args):
    if args.source:
        if args.parameter or any(x is not None for x in (args.x, args.y, args.z, args.u, args.v, args.tolerance)):
            parser.error("Use either --source or explicit equations with bounds")
        with args.source.open("rb") as file:
            data = file.read(16385)
        if len(data) > 16384:
            parser.error("Input exceeds 16 KiB")
        law = json.loads(data)
        if not isinstance(law, dict):
            parser.error("Expected an XYZ definition")
        # Accept the first standalone evaluator's source format as well.
        if law.get("kind") == "surface" and "version" not in law:
            del law["kind"]
            law["version"] = "xyz.v1"
        if law.get("version") != "xyz.v1":
            parser.error("Expected xyz.v1")
        law.setdefault("parameters", [])
        return law
    if any(x is None for x in (args.x, args.y, args.z, args.u, args.v)):
        parser.error("Supply --x, --y, --z, --u MIN MAX and --v MIN MAX")
    bindings = [dict(name=name, value=float(value), bounds=[float(lo), float(hi)])
                for name, value, lo, hi in args.parameter]
    return dict(version="xyz.v1", coordinates=[args.x, args.y, args.z], u=args.u, v=args.v,
                parameters=bindings, tolerance_mm=0.005 if args.tolerance is None else args.tolerance)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new output directory")
    parser.add_argument("--cli", required=True, type=Path)
    parser.add_argument("--source", type=Path)
    for name in ("x", "y", "z"):
        parser.add_argument("--" + name)
    for name in ("u", "v"):
        parser.add_argument("--" + name, nargs=2, type=float, metavar=("MIN", "MAX"))
    parser.add_argument("--parameter", action="append", nargs=4, default=[], metavar=("NAME", "VALUE", "MIN", "MAX"))
    parser.add_argument("--tolerance", type=float, help="position tolerance in mm, default 0.005")
    args = parser.parse_args()
    try:
        law = read_definition(parser, args)
        json.dumps(law, allow_nan=False)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    cli = args.cli.resolve(strict=True)
    os.environ.update(SOLIDCRAFT_CLI=str(cli), SOLIDCRAFT_NO_DOWNLOAD="1")
    import solidcraft as sc

    folder = args.output.resolve()
    if folder.exists():
        parser.error("Choose a new output folder")
    # The CLI resolves its allowed paths at startup. It ignores missing folders.
    folder.mkdir(parents=True)
    opts = dict(cli=str(cli), allow_paths=[str(folder)])
    path = folder / "Surface.sc"
    try:
        with sc.headless(**opts) as doc:
            result = doc.cmd.surface.law_patch(law=law, name="UserSurface", body_name="Sheet")
            bound = result["position_bound_mm"]
            if result.get("warning") or bound is None or not 0 <= bound <= law["tolerance_mm"]:
                raise ValueError(result)
            print(result, flush=True)
            doc.call("file.save_as", path=str(path))
            save(folder / "Surface.json", law)
            save(folder / "Fit.json", dict(position_bound_mm=bound, spans=result["spans"]))
    except sc.SolidCraftError as error:
        if not any(folder.iterdir()):
            folder.rmdir()
        parser.error(str(error))
    with sc.headless(design=str(path), **opts) as doc:
        definition = doc.call("timeline.inspect", feature="UserSurface")["definition"]
        if definition["law"] != law or "net" in definition:
            raise ValueError("The saved feature did not preserve its source")
        report = doc.call("inspect.measure")
        sheet, = report["bodies"]
        if sheet["closed"] or sheet["kernel"] != dict(edges=4, vertices=4, shells=1, faces=1):
            raise ValueError(sheet)
        save(folder / "Reopened.json", report)
        print(path, sheet["kernel"], flush=True)


if __name__ == "__main__":
    main()
