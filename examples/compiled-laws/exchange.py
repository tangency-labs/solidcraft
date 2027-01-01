"""Run the adapter diagnostic in one fresh directory per case."""
import argparse
import json
from pathlib import Path
import subprocess
import time

from reference import reference


def make_recipe(name, params):
    ring = name.startswith("T")
    keys = ("major", "minor", "amplitude", "n", "m", "phase") if ring else (
        "radius", "amplitude", "k", "phase"
    )
    if name == "S4":
        keys += ("elevation", "bands")
    recipe = dict(zip(keys, params, strict=True))
    recipe["family"] = "latitude.v1" if name == "S4" else ("torus.v1" if ring else "sphere.v1")
    return recipe


def run(exe, root, name, params):
    recipe = make_recipe(name, params)
    volume = reference(name, params)
    case = root / name
    case.mkdir()
    data = json.dumps(recipe, allow_nan=False)
    (case / "recipe.json").write_text(data + "\n", encoding="utf-8")
    started = time.monotonic()
    with (case / "run.log").open("w", encoding="utf-8") as log:
        result = subprocess.run(
            [exe, data, str(volume)], cwd=case, stdout=log, stderr=subprocess.STDOUT,
            check=False,
        )
    elapsed = time.monotonic() - started
    print(name, result.returncode, f"{elapsed:.2f}s", flush=True)
    return {"case": name, "reference_mm3": volume, "exit": result.returncode, "seconds": elapsed}


def main():
    cases = json.loads(Path(__file__).with_name("cases.json").read_text())
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--case", choices=cases)
    args = parser.parse_args()
    exe = args.exe.resolve(strict=True)
    args.output.mkdir(parents=True)
    results = []
    for name, params in cases.items():
        if args.case and args.case != name:
            continue
        results.append(run(exe, args.output, name, params))
        (args.output / "report.json").write_text(
            json.dumps(results, indent=2) + "\n", encoding="utf-8"
        )
    return int(any(row["exit"] for row in results))


if __name__ == "__main__":
    raise SystemExit(main())
