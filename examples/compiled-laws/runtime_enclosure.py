"""Build an editable law-topped solid from a cylinder or box in a new design.

Run with the SolidCore CLI and matching generated Python client. The examples
use millimetres and need no separate evaluator. Each result has an editable
Law Patch and a Split Body that follows the patch feature.
"""
import argparse
import math
import os
from pathlib import Path

from runtime_demo import save, solid, verify


def enclose(doc, shape, law):
    """Cut a fresh 18 mm blank with a bounded graph and keep the lower solid.

    The caller supplies a height graph spanning the footprint. Its height
    must stay strictly between 1 and 18 mm over that footprint. Use a new
    empty session so a rejected construction can be discarded as a whole.
    """
    body = "Enclosure"
    if shape == "box":
        doc.cmd.solid.box(corner=[-8, -8, 0], length=16, width=16, height=18, body_name=body)
    elif shape == "cylinder":
        doc.cmd.solid.cylinder(base=[0, 0, 0], radius=10, height=18, body_name=body)
    else:
        raise ValueError(shape)
    patch = doc.cmd.surface.law_patch(law=law, name="Roof", body_name="Sheet")
    if patch.get("warning"):
        raise ValueError(patch)
    if law["version"] == "xyz.v1":
        if not 0 <= patch["position_bound_mm"] <= law["tolerance_mm"]:
            raise ValueError(patch)
        print("Roof", patch["spans"], patch["position_bound_mm"], flush=True)
    split = doc.cmd.solid.split_body(
        body=body, tool_sheet="body", tool_body_features=[patch["feature"]],
        keep_name_at=[0, 0, 1], name="CutToRoof", body_name="Offcut",
    )
    if split["created_bodies"] != ["Offcut"] or split.get("warning"):
        raise ValueError(split)
    doc.cmd.solid.remove(bodies=["Sheet", "Offcut"], name="KeepLowerSolid")
    result, = doc.call("inspect.measure")["bodies"]
    if result["name"] != body or not result["closed"] or result["notes"] or result["kernel"]["shells"] != 1:
        raise ValueError(result)
    return patch["feature"]


def example(case, amplitude):
    if case == "Ripple":
        # The phase reaches 5.5*pi at the rim. Depending only on r² keeps
        # the centre differentiable and avoids division by radius.
        k = 5.5 * math.pi / math.log(7)
        s = "(0.01*(u*u+v*v))"
        z = f"6+A*exp(-0.7*{s}-10*{s}*{s}*{s}*{s})*cos({k}*ln(1+6*{s}))"
        law = dict(version="xyz.v1", coordinates=["u", "v", z],
                   u=[-10.25, 10.25], v=[-10.25, 10.25], tolerance_mm=0.05,
                   parameters=[dict(name="A", value=amplitude, bounds=[0, 1.5])])
        # Independent disk integral in squared radius normalized by R².
        n = 16384
        samples = ((i + 0.5) / n for i in range(n))
        mean = math.fsum(math.exp(-0.7*t - 10*t**4)*math.cos(k*math.log1p(6*t)) for t in samples) / n
        return law, 100 * math.pi * (6 + amplitude * mean)
    # Over a radius-10 disk the mean of r² is 50. The odd cubic integrates
    # to zero and equals 1000*cos(3 theta) on the rim. Over a 16 mm square
    # centred at the origin, the mean of u²+v² is 128/3.
    if case == "Wave":
        equation = "10+A*(0.5-0.005*(u*u+v*v)+0.001*u*(u*u-3*v*v))"
        volume = 100 * math.pi * (10 + amplitude / 4)
    else:
        equation = "10+A*(1-0.01*(u*u+v*v))"
        if case == "Box":
            volume = 256 * (10 + amplitude * (1 - 128 / 300))
        else:
            volume = 100 * math.pi * (10 + amplitude / 2)
    law = dict(version="graph.v1", u=[-12, 12], v=[-12, 12], height=equation,
               parameters=[dict(name="A", value=amplitude, bounds=[0, 5])])
    return law, volume


def run(sc, opts, folder, case, amplitude, audit):
    shape = "box" if case == "Box" else "cylinder"
    law, volume = example(case, amplitude)
    if case == "Ripple":
        save(folder / "Ripple.json", law)
        print("Integral", volume, flush=True)
    with sc.headless(**opts) as doc:
        feature = enclose(doc, shape, law)
        mesh = dict(curved_faces="chord", flat_faces="compact", quality="fine") if case == "Ripple" else None
        solid(sc, opts, folder, doc, case, volume, audit, stl_options=mesh)
    with sc.headless(design=str(folder / (case + ".sc")), **opts) as doc:
        saved = doc.call("timeline.inspect", feature=feature)["definition"]["law"]
        if saved != law:
            raise ValueError(saved)
        other = 1 if amplitude != 1 else 3
        if case == "Ripple":
            other = 0.5 if amplitude != 0.5 else 1.2
        saved["parameters"][0]["value"] = other
        doc.cmd.timeline.redefine(feature=feature, command="surface.law_patch",
                                  params=dict(law=saved, name="Roof", body_name="Sheet"))
        _, changed = example(case, other)
        for step, expected in (("edited", changed), ("undo", volume), ("redo", changed)):
            if step != "edited":
                doc.call("edit." + step)
            body = verify(doc, expected, folder / f"{case}.{step}.json", 1e-4 if case == "Ripple" else 1e-8)
            if body["kernel"]["faces"] != (6 if case == "Box" else 3):
                raise ValueError(body)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory")
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--case", choices=("Box", "Dome", "Wave", "Ripple", "all"), default="all")
    parser.add_argument("--amplitude", type=float, help="mm, default 3. For --case Ripple use 0 to 1.5, default 1.2. The all run keeps Ripple at 1.2.")
    parser.add_argument("--audit", action="store_true", help="reimport CAD exports and check the STL mesh")
    args = parser.parse_args()
    limit = 1.5 if args.case == "Ripple" else 5
    if args.amplitude is not None and not 0 <= args.amplitude <= limit:
        parser.error(f"amplitude must be in [0, {limit}] mm")
    cli = args.cli.resolve(strict=True)
    os.environ.update(SOLIDCRAFT_CLI=str(cli), SOLIDCRAFT_NO_DOWNLOAD="1")
    import solidcraft as sc

    folder = args.output.resolve()
    folder.mkdir(parents=True)
    opts = dict(cli=str(cli), allow_paths=[str(folder)])
    for case in (("Box", "Dome", "Wave", "Ripple") if args.case == "all" else (args.case,)):
        amplitude = args.amplitude
        if case == "Ripple" and args.case == "all":
            amplitude = 1.2
        if amplitude is None:
            amplitude = 1.2 if case == "Ripple" else 3.0
        run(sc, opts, folder, case, amplitude, args.audit)


if __name__ == "__main__":
    main()
