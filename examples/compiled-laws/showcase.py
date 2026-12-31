"""Create fitted law features in a fresh desktop instance or headless process."""
import argparse
import json
import math
import os
from pathlib import Path
import socket
import subprocess
import sys
import time

from exchange import make_recipe
from reference import reference

CASES = json.loads(Path(__file__).with_name("cases.json").read_text(encoding="utf-8"))


def params(case, x=0):
    return dict(recipe=make_recipe(case, CASES[case]), center=[x, 0, 0],
                name=f"Law{case}", body_name=f"Body{case}", operation="new")


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, allow_nan=False) + "\n", encoding="utf-8")


def edit_amplitude(case):
    # Editing an unmodulated control to zero would leave undo with no edit.
    return 2 if case in ("T0", "S0") else 0


def prepare(folder, case):
    folder.mkdir()
    write_json(folder / "create.json", {"commands": [
        {"command": "solid.law_surface", "params": params(case)},
    ]})
    write_json(folder / "edit.json", {"commands": [
        {"command": "timeline.redefine", "params": redefine(case, edit_amplitude(case))},
        {"command": "edit.undo", "params": {}},
        {"command": "edit.redo", "params": {}},
        {"command": "edit.undo", "params": {}},
    ]})


def redefine(case, amplitude, x=0):
    spec = params(case, x)
    spec["recipe"]["amplitude"] = amplitude
    return dict(feature=spec["name"], command="solid.law_surface", params=spec)


def measure(d, case, folder, stage, edited=False, harmonic=None):
    report = d.call("inspect.measure")
    write_json(folder / f"{stage}.json", report)
    p = list(CASES[case])
    ring = case.startswith("T")
    if edited:
        p[2 if ring else 1] = edit_amplitude(case)
    if harmonic is not None:
        p[2] = harmonic
    expected = reference(case, p)
    actual = report["total"]["volume_mm3"]
    body, = report["bodies"]
    topology = body["kernel"]
    if (not body["closed"] or body["name"] != f"Body{case}" or body["notes"]
            or topology["shells"] != 1 or topology["faces"] != (16 if ring else 6)
            or topology["vertices"]-topology["edges"]+topology["faces"] != (0 if ring else 2)):
        raise ValueError((case, stage, body))
    if not math.isfinite(actual) or abs(actual / expected - 1) > 0.001:
        raise ValueError((case, stage, actual, expected))


def headless(sc, cli, folder, case):
    design = folder / f"{case}.sc"
    opts = dict(cli=str(cli), allow_paths=[str(folder)])
    with sc.headless(**opts) as d:
        d.cmd.solid.law_surface(**params(case))
        measure(d, case, folder, "created")
        d.call("file.save_as", path=str(design))
    with sc.headless(design=str(design), **opts) as d:
        measure(d, case, folder, "reopened")
        d.cmd.timeline.redefine(**redefine(case, edit_amplitude(case)))
        measure(d, case, folder, "edited", True)
        d.call("edit.undo")
        measure(d, case, folder, "undone")
        d.call("edit.redo")
        measure(d, case, folder, "redone", True)
        d.call("edit.undo")
        if case == "S1":
            change = redefine(case, 5)
            change["params"]["recipe"]["k"] = 3
            d.cmd.timeline.redefine(**change)
            measure(d, case, folder, "harmonic", harmonic=3)
            d.call("edit.undo")
        try:
            d.cmd.timeline.redefine(**redefine(case, 100))
        except sc.SolidCraftError as error:
            write_json(folder / "rejected.json", {"message": str(error)})
        else:
            raise ValueError("The invalid amplitude was accepted")
        measure(d, case, folder, "restored")
        for ext in ("igs", "step", "3mf", "stl"):
            dest = folder / f"{case}.{ext}"
            mesh_options = dict(chord=0.025) if ext in ("stl", "3mf") else {}
            result = d.call("file.export", path=str(dest), **mesh_options)
            write_json(folder / f"export-{ext}.json", result)
            if dest.stat().st_size == 0 or result.get("warnings"):
                raise ValueError((dest, result))


def check_pair(d, folder, stage):
    report = d.call("inspect.measure")
    write_json(folder / f"{stage}.json", report)
    bodies = {b["name"]: b for b in report["bodies"]}
    if report["body_count"] != 2 or set(bodies) != {"BodyT1", "BodyS1"}:
        raise ValueError("Expected the two named showcase bodies")
    for name, side in (("T1", -1), ("S1", 1)):
        b = bodies["Body"+name]
        volume = reference(name, CASES[name])
        near = b["bbox"]["max" if side < 0 else "min"][0]
        if (not b["closed"] or b["kernel"]["shells"] != 1 or near*side <= 0
                or not math.isclose(b["volume_mm3"], volume, rel_tol=0.001)):
            raise ValueError((name, stage, b))


def pair(d, folder):
    d.cmd.solid.law_surface(**params("T1", -50))
    d.call("solid.law_surface", **params("S1", 50))
    d.cmd.timeline.redefine(**redefine("T1", 1, -50))
    d.call("edit.undo")
    d.call("edit.redo")
    d.call("edit.undo")
    check_pair(d, folder, "pair")
    d.call("file.save_as", path=str(folder / "Showcase.sc"))


def live(sc, cli, desktop, folder):
    """Open a separate window and check its control owner before any change."""
    if sys.platform != "win32":
        raise RuntimeError("This launcher uses the Windows control discovery directory")
    directory = Path(os.getenv("SOLIDCRAFT_CONTROL_DIR") or
                     Path(os.environ["LOCALAPPDATA"]) / "SolidCraft" / "control")
    with socket.socket() as listener:
        try:
            listener.bind(("127.0.0.1", 7878))
        except OSError:
            listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    app = subprocess.Popen([str(desktop.resolve(strict=True)), "--control", str(port)], cwd=folder)
    owner = directory / f"{port}.pid"
    deadline = time.monotonic() + 90
    while app.poll() is None and time.monotonic() < deadline:
        if owner.exists() and (directory / f"{port}.token").exists():
            fields = owner.read_text(encoding="utf-8").split()
            if fields and fields[0] == str(app.pid) and "control" in fields:
                break
        time.sleep(0.25)
    else:
        raise RuntimeError("The new window did not claim its control port")
    d = sc.connect(f"127.0.0.1:{port}", cli=str(cli), allow_paths=[str(folder)])
    try:
        d.describe("solid.law_surface")
        d.call("file.new", name="Law surfaces")
        pair(d, folder)
        d.call("view.fit")
        return d
    except BaseException:
        d.close()
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--case", choices=CASES)
    parser.add_argument("--cli", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--desktop", type=Path)
    mode.add_argument("--prepare-only", action="store_true")
    mode.add_argument("--pair", action="store_true")
    args = parser.parse_args()
    if not args.prepare_only and not args.cli:
        parser.error("--cli is required for modelling")
    if (args.desktop or args.pair) and args.case:
        parser.error("the showcase uses T1 and S1 together")
    if not args.prepare_only:
        cli = args.cli.resolve(strict=True)
        os.environ.update(SOLIDCRAFT_CLI=str(cli), SOLIDCRAFT_NO_DOWNLOAD="1")
        import solidcraft as sc
        if not cli.samefile(sc.find_cli()):
            raise RuntimeError("Python resolved a different SolidCraft executable")
        print(sc.__file__, cli, flush=True)
    output = args.output.resolve()
    output.mkdir(parents=True)
    if args.desktop:
        return live(sc, cli, args.desktop, output)
    if args.pair:
        options = dict(cli=str(cli), allow_paths=[str(output)])
        with sc.headless(**options) as session:
            pair(session, output)
        with sc.headless(design=str(output / "Showcase.sc"), **options) as session:
            check_pair(session, output, "pair-reopened")
        return None
    for case in ([args.case] if args.case else CASES):
        folder = output / case
        prepare(folder, case)
        if not args.prepare_only:
            headless(sc, cli, folder, case)
        print(case, folder, flush=True)
    return None


if __name__ == "__main__":
    d = main()
    if d is not None and not sys.flags.interactive:
        d.close()
