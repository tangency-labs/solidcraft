"""Exercise refusal, rollback and equivalent formula edits through the local CLI."""
import argparse
import math
import os
from pathlib import Path

from check_iges import require
from showcase import params, write_json
from verify import compare, step_nets


def redefine(session, spec):
    session.cmd.timeline.redefine(feature=spec["name"], command="solid.law_surface", params=spec)


def refusals(sc, session, case, edits, folder):
    evidence = {}
    baseline = session.call("inspect.measure")
    for edit in edits:
        spec = params(case)
        spec["recipe"].update(edit)
        try:
            redefine(session, spec)
        except sc.SolidCraftError as error:
            evidence[str(edit)] = str(error)
        else:
            raise ValueError(("invalid edit accepted", edit))
        require(session.call("inspect.measure") == baseline, ("state changed after refusal", edit))
    write_json(folder / f"{case}-refusals.json", evidence)
    print(case, len(evidence), "refusals", flush=True)


def export(session, folder, name):
    path = folder / (name+".step")
    reply = session.call("file.export", path=str(path))
    require(not reply.get("warnings"), reply)
    return step_nets(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("folder", type=Path)
    args = parser.parse_args()
    cli = args.cli.resolve(strict=True)
    os.environ.update(SOLIDCRAFT_CLI=str(cli), SOLIDCRAFT_NO_DOWNLOAD="1")
    import solidcraft as sc
    require(cli.samefile(sc.find_cli()), "wrong CLI")
    folder = args.folder.resolve()
    folder.mkdir(parents=True)
    results = {}
    for case, edits in {
        "T1": [dict(minor=3), dict(major=13), dict(major=0), dict(n=0), dict(n=33),
               dict(m=-33), dict(m=1.5), dict(n=2**32), dict(phase=1e9),
               dict(family="torus.v9"), dict(unknown=True)],
        "S1": [dict(radius=5), dict(radius=-1), dict(k=0), dict(k=33), dict(k=1.25)],
        "S4": [dict(bands=0), dict(bands=17), dict(elevation=20)],
    }.items():
        spec = params(case)
        with sc.headless(cli=str(cli), allow_paths=[str(folder)]) as d:
            d.cmd.solid.law_surface(**spec)
            refusals(sc, d, case, edits, folder)
            baseline = export(d, folder, case)
            for change in ("phase", "sign"):
                updated = params(case)
                recipe = updated["recipe"]
                if change == "phase":
                    recipe["phase"] += math.tau
                else:
                    recipe["amplitude"] *= -1
                    recipe["phase"] += math.pi
                redefine(d, updated)
                key = case+"-"+change
                results[key] = compare(export(d, folder, key), baseline)
                d.call("edit.undo")
            results[case+"-undo"] = compare(export(d, folder, case+"-undo"), baseline)
            if case == "T1":
                mirrored = params("T1")
                mirrored["recipe"]["m"] *= -1
                redefine(d, mirrored)
                reflected = [(u, v, [[(x,y,-z) for x,y,z in reversed(row)] for row in grid])
                             for u,v,grid in baseline]
                results["T3-reflected"] = compare(export(d, folder, "T3"), reflected)
        print(case, results, flush=True)
        write_json(folder / "equivalent-control-deltas-mm.json", results)


if __name__ == "__main__":
    main()
