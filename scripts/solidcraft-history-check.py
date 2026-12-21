#!/usr/bin/env python3
r"""Check a trusted native parts/assembly corpus through the command-line engine.

From the repo root, with Python 3.10+ and the CLI from this checkout:
  python scripts/solidcraft-history-check.py /path/to/gt_motors /new/output \
      --cli /path/to/solidcraft-cli --fillet components/36_toe_bracket.scprt

The output directory must be new, outside the corpus. It contains copies of
the designs, generated TSX, fresh native builds, and report.json. Keep it
private. No scripts in the corpus are executed. For linked assemblies only
direct .scprt links within the supplied corpus are supported.

Every run compares the current engine's native opening with a clean process
given only TSX and the explicitly bound linked parts, then opens the saved
result in another clean process. Body comparisons are geometric and topology
invariants, not a proof of pointwise equality. The optional fillet check uses
the native edit command, not the GUI. An assembly compares named face references
per imported body. Regenerated B-rep payload hashes and per-body face order
are reported separately because they can vary across kernels. Older files with
upgraded feature fields are checked against an independent native open/save.
"""

import argparse
import concurrent.futures
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import time
import zipfile


def document(path):
    with zipfile.ZipFile(path) as archive:
        if archive.getinfo("document.json").file_size > 128 << 20:
            raise ValueError("oversized document")
        return json.loads(archive.read("document.json"))


def stage(root, output):
    """Copy just local native designs. Never derive an allowed path from a model."""
    paths = {}
    for path in root.rglob("*"):
        if path.suffix.lower() not in {".scprt", ".scasm"}:
            continue
        if not path.is_file() or path.resolve() != path:
            raise ValueError(f"expected a regular local design: {path.name}")
        key = path.relative_to(root).as_posix()
        dest = output / "input" / key
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, dest)
        paths[key] = dest
    if not paths:
        raise ValueError("no .scprt or .scasm files found")
    return paths


def bindings(key, paths):
    doc = document(paths[key])
    imports = {f["id"]: f["file"] for f in doc["features"] if f["type"] == "import"}
    assets = {}
    for link in doc.get("links", {}).values():
        name = imports.pop(link["feature"])
        relative = link["path"]
        candidate = (Path(key).parent / relative).as_posix()
        if (not key.endswith(".scasm") or not name.endswith(".scprt")
                or candidate not in paths or paths[candidate].name != name
                or relative != Path(relative).as_posix()
                or Path(relative).is_absolute() or ".." in Path(relative).parts):
            raise ValueError("unapproved assembly dependency")
        target = paths[candidate]
        if name in assets:
            if assets[name] != str(target):
                raise ValueError("ambiguous dependency")
            continue
        dependency = document(target)
        if dependency.get("links") or any(f["type"] == "import" for f in dependency["features"]):
            raise ValueError("recursive dependency")
        assets[name] = str(target)
    if imports:
        raise ValueError("unbound import")
    return assets


def command(name, **values):
    return {"command": name, "params": values}


INSPECT = command("document.inspect", measure=True)
SOURCE = command("code.source")


def run(args, folder, commands, design=None, save=None):
    script = folder / "commands.json"
    script.write_text(json.dumps({"commands": commands}, ensure_ascii=False), encoding="utf-8")
    argv = [args.cli, "run", script, "--results"]
    if design:
        argv += ["--in", design]
    if save:
        argv += ["--save", save]
    env = os.environ.copy()
    for var in ("SOLIDCRAFT_SETTINGS_DIR", "SOLIDCRAFT_CONTROL_DIR", "APPDATA", "LOCALAPPDATA",
                "XDG_CONFIG_HOME", "XDG_DATA_HOME", "HOME", "USERPROFILE"):
        env[var] = str(folder / "settings")
    env.update(SOLIDCRAFT_GPU="cpu", SOLIDCRAFT_NO_DOWNLOAD="1", RAYON_NUM_THREADS="3")
    proc = subprocess.run(argv, capture_output=True, timeout=args.timeout, cwd=folder, env=env)
    if proc.returncode:
        raise RuntimeError(f"CLI exit {proc.returncode}: {proc.stderr.decode('utf-8', 'replace')[-600:]}")
    result = json.loads(proc.stdout)
    if len(result) != len(commands):
        raise ValueError("missing command results")
    return result


def compare(expected, actual, path, measured=False):
    """Record the first mismatching field. History and metadata use exact values."""
    if measured and isinstance(expected, float) and type(actual) in (int, float):
        if math.isclose(expected, actual, rel_tol=1e-8, abs_tol=1e-6):
            return
    if type(expected) is not type(actual):
        raise ValueError(f"{path}: type changed")
    if isinstance(expected, dict):
        if expected.keys() != actual.keys():
            raise ValueError(f"{path}: keys changed {sorted(expected.keys() ^ actual.keys())[:5]}")
        for key in expected:
            compare(expected[key], actual[key], f"{path}.{key}", measured)
    elif isinstance(expected, list):
        if len(expected) != len(actual):
            raise ValueError(f"{path}: length changed {len(expected)} to {len(actual)}")
        for i, (a, b) in enumerate(zip(expected, actual)):
            compare(a, b, f"{path}[{i}]", measured)
    elif expected != actual:
        raise ValueError(f"{path}: value changed")


def verify_open(args, folder, design, enabled, row):
    original = document(design)
    if original["features"] == enabled["features"]:
        return
    # A version upgrade can make implicit defaults explicit. Require an
    # independent ordinary open/save without any Code command to match.
    migrated = design.with_name(design.name + ".migration.sc")
    run(args, folder, [command("document.inspect")], design, migrated)
    native = document(migrated)
    compare(native["features"], enabled["features"], "native upgrade")
    before = original["features"]
    after = native["features"]
    compare([[f["id"], f["type"]] for f in before], [[f["id"], f["type"]] for f in after], "original sequence")
    row["native_upgrade_ids"] = [a["id"] for a, b in zip(before, after) if a != b]


def records(expected, actual, row):
    # A file's stem sets the displayed design name on Save As.
    for doc in (expected, actual):
        doc.pop("name", None)
    # Keep comparison of ids, body names, placements, links, joint frames,
    # constraints and other references exact. Index order *within* one imported
    # body's face list and hashes of regenerated records are reported separately.
    reordered = changed = 0
    for a, b in zip(expected["features"], actual["features"]):
        if a["type"] == b["type"] == "import":
            changed += a.pop("records_blob") != b.pop("records_blob")
            for original, rebuilt in zip(a["link_faces"], b["link_faces"]):
                reordered += original != rebuilt
                original.sort()
                rebuilt.sort()
    row.update(changed_import_payloads=changed, reordered_body_face_lists=reordered)
    compare(expected, actual, "document")


def geometry(data):
    timeline = [{k: v for k, v in step.items() if k != "ms"} for step in data["timeline"]]
    for step in timeline:
        if step.get("error"):
            raise ValueError(f"feature {step['id']}: {step['error']}")
    if not data["bodies"]:
        raise ValueError("no bodies measured")
    for body in data["bodies"]:
        if not all(k in body for k in ("volume_mm3", "area_mm2", "bbox", "faces", "edges", "center_of_mass")):
            raise ValueError("incomplete body measurement")
    return dict(timeline=timeline, bodies=data["bodies"], sketches=data.get("sketches", []))


def fillet(args, folder, design, original, text, native):
    """Exercise feature 2, the original four-edge Anchor radii on the toe bracket."""
    features = original["features"]
    fillet = features[1]
    if (fillet["id"], fillet["type"], fillet["radius"], len(fillet["edge_names"])) != (2, "fillet", "4", 4):
        raise ValueError("expected a 4 mm four-edge fillet at feature 2")
    edited = folder / "edited.sc"
    results = run(args, folder, [
        command("timeline.edit", feature=2, set={"radius": "3 mm"}), SOURCE, INSPECT,
        command("edit.undo"), SOURCE, command("edit.redo"), SOURCE,
    ], design, edited)
    changed = results[1]
    if text == changed["source"] or results[4]["source"] != text or results[6]["source"] != changed["source"]:
        raise ValueError("native edit did not update source or survive undo/redo")
    expected = {**fillet, "radius": "3 mm"}
    compare([features[0], expected, *features[2:]], document(edited)["features"], "edited features")
    edited_geometry = geometry(results[2])
    if [b["area_mm2"] for b in edited_geometry["bodies"]] == [b["area_mm2"] for b in native["bodies"]]:
        raise ValueError("radius edit had no measurable effect")
    restored = folder / "restored.sc"
    current, inspection = run(args, folder, [SOURCE, INSPECT], edited)
    compare(changed["source"], current["source"], "reopened edit")
    compare(edited_geometry, geometry(inspection), "reopened geometry", True)
    _, source, inspection = run(args, folder, [
        command("code.apply", source=text, revision=current["revision"]), SOURCE, INSPECT,
    ], edited, restored)
    compare(text, source["source"], "source restoration")
    compare(features, document(restored)["features"], "restored history")
    compare(native, geometry(inspection), "restored geometry", True)


def check(args, key, paths):
    started = time.monotonic()
    row = {"path": key, "ok": False, "stage": "stage"}

    def verify(stage, fn, *values):
        # A history mismatch must not conceal whether the bodies rebuilt.
        try:
            fn(*values)
        except ValueError as error:
            row.setdefault("failures", {})[stage] = str(error)[:300]
        else:
            row.setdefault("verified", []).append(stage)

    try:
        design = paths[key]
        folder = args.output / "work" / key
        folder.mkdir(parents=True)
        assets = bindings(key, paths)
        row["assets"] = len(assets)
        row["stage"] = "native"
        baseline = design.with_name(design.name + ".native.sc")
        inspection, revision, enabled = run(args, folder, [INSPECT, command("code.enable"), SOURCE], design, baseline)
        native = geometry(inspection)
        original = document(baseline)
        timeline = original["features"]
        row.update(features=len(timeline), bodies=len(native["bodies"]), sketches=len(native["sketches"]),
                   links=len(original.get("links", {})), occurrences=len(original.get("occurrences", [])),
                   warnings=sum(bool(f.get("warning")) for f in native["timeline"]))
        for item in ("joints", "links", "studies"):
            row["assembly_" + item] = len(original.get("assembly", {}).get(item, []))
        row["stage"] = "enable"
        verify("original", verify_open, args, folder, design, original, row)
        compare(revision["revision"], enabled["revision"], "enabled revision")
        text = enabled["source"]
        (folder / "history.tsx").write_bytes(text.encode())
        row["source_bytes"] = len(text.encode())
        row["source_sha256"] = hashlib.sha256(text.encode()).hexdigest()
        row["stage"] = "fresh"
        rebuilt = design.with_name(design.name + ".rebuilt.sc")
        # Deliberately no --in. A baseline or its native caches cannot supply the history.
        params = {"source": text}
        if assets:
            params["assets"] = assets
        revision, fresh, inspection = run(args, folder, [command("code.apply", **params), SOURCE, INSPECT], save=rebuilt)
        compare(revision["revision"], fresh["revision"], "fresh revision")
        verify("source", compare, text, fresh["source"], "applied source")
        row["stage"] = "records"
        verify("records", records, original, document(rebuilt), row)
        row["stage"] = "geometry"
        verify("geometry", compare, native, geometry(inspection), "fresh", True)
        row["stage"] = "reopen"
        reopened, inspection = run(args, folder, [SOURCE, INSPECT], rebuilt)
        verify("reopened_source", compare, text, reopened["source"], "reopened source")
        verify("reopened_geometry", compare, native, geometry(inspection), "reopened", True)
        if key == args.fillet:
            row["stage"] = "fillet"
            fillet(args, folder, rebuilt, original, text, native)
            row["fillet"] = True
        row.update(ok="failures" not in row, stage="complete")
    except (OSError, RuntimeError, ValueError, KeyError, IndexError, TypeError,
            subprocess.TimeoutExpired, zipfile.BadZipFile) as exc:
        row["error"] = str(exc)[:650]
    row["seconds"] = round(time.monotonic() - started, 2)
    return row


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("root", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--cli", default="solidcraft-cli")
    p.add_argument("--jobs", type=int, default=1)
    p.add_argument("--timeout", type=int, default=3600, help="seconds per CLI invocation")
    p.add_argument("--only", action="append", help="relative path of a design to test (repeatable)")
    p.add_argument("--fillet", help="relative path for the optional four-edge radius check")
    args = p.parse_args()
    binary = shutil.which(args.cli)
    if not binary or args.jobs < 1 or args.timeout < 1:
        p.error("provide a CLI executable and positive jobs and timeout")
    args.cli = Path(binary).resolve()
    args.root = args.root.resolve(strict=True)
    args.output = args.output.resolve()
    if args.output.is_relative_to(args.root) or args.output.exists():
        p.error("use a new output directory outside the original designs")
    args.output.mkdir(parents=True)
    paths = stage(args.root, args.output)
    keys = sorted(set(args.only or paths))
    if not set(keys) <= paths.keys() or (args.fillet and args.fillet not in keys):
        p.error("unknown design or unselected fillet case")
    results = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
        futures = [pool.submit(check, args, key, paths) for key in keys]
        for future in concurrent.futures.as_completed(futures):
            row = future.result()
            results.append(row)
            print(json.dumps(row), flush=True)
            (args.output / "report.json").write_text(
                json.dumps(sorted(results, key=lambda x: x["path"]), indent=2) + "\n", encoding="utf-8")
    return int(any(not row["ok"] for row in results))


if __name__ == "__main__":
    raise SystemExit(main())
