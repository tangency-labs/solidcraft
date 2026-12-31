"""SolidCraft command workflow shared by the two T2/S2 examples."""
import argparse
from hashlib import sha256
import json
import math
import os
from pathlib import Path
import sys


def insert(session, path, name):
    # The generic Insert CAD command also handles IGES by file extension.
    info = session.call("file.insert_step", path=str(path), name=name, flatten=True)
    if info.get("warning") or info.get("warnings") or len(info["created_bodies"]) != 1:
        raise ValueError(info)
    return info["created_bodies"][0]


def measure(session, count):
    report = session.call("inspect.measure")
    bodies = report["bodies"]
    if len(bodies) != count:
        raise ValueError(report)
    for body in bodies:
        volume = body["volume_mm3"]
        if (not body["closed"] or body["kernel"]["shells"] != 1 or body["notes"]
                or not math.isfinite(volume) or volume <= 0):
            raise ValueError(body)
    return bodies


def run(operation, stem):
    work = Path(__file__).resolve().parents[3] / "law-d983-run"
    parser = argparse.ArgumentParser(description=f"Create and verify {stem} in SolidCraft")
    parser.add_argument("--verified", type=Path, default=work / "verified")
    parser.add_argument("--out", type=Path, help="output folder, defaults to booleans beside verified")
    parser.add_argument("--cli", type=Path, default=os.getenv("SOLIDCRAFT_CLI") or
                        work / "appcheck/debug/solidcraft-cli.exe")
    args = parser.parse_args()
    root = args.verified.resolve(strict=True)
    cli = args.cli.resolve(strict=True)
    out = (args.out or root.parent / "booleans").resolve()
    files = [(root / case / f"{case}.igs").resolve(strict=True) for case in ("T2", "S2")]
    manifest = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
    hashes = {}
    for path in files:
        key = path.relative_to(root).as_posix()
        hashes[key] = sha256(path.read_bytes()).hexdigest()
        if hashes[key] != manifest["sha256"][key]:
            raise ValueError(f"Input differs from the verified IGES file: {path}")
    out.mkdir(parents=True, exist_ok=True)
    design, iges, report = [out / f"{stem}.{suffix}" for suffix in ("sc", "igs", "json")]
    for dest in (design, iges, report):
        if dest.exists():
            raise FileExistsError(f"{dest} exists. Use --out with a fresh directory.")
    os.environ.update(SOLIDCRAFT_CLI=str(cli), SOLIDCRAFT_NO_DOWNLOAD="1")
    if (work / "client/solidcraft").is_dir() and cli.is_relative_to(work):
        sys.path.insert(0, str(work / "client"))
    import solidcraft as sc

    opts = dict(cli=str(cli), allow_paths=[str(root), str(out)])
    with sc.headless(**opts) as d:
        print("Loading", *files, flush=True)
        target, tool = [insert(d, path, "Read" + path.stem) for path in files]
        inputs = {b["name"]: b for b in measure(d, 2)}
        a, b = [inputs[name]["volume_mm3"] for name in (target, tool)]
        print(stem, target, operation, tool, flush=True)
        status = d.call("solid.combine", target=target, tools=[tool], operation=operation,
                        keep_tools=False, name=stem)
        if status.get("warning"):
            raise ValueError(status)
        result, = measure(d, 1)
        volume = result["volume_mm3"]
        overlap = a + b - volume if operation == "join" else a - volume
        if not 0 < overlap < min(a, b):
            raise ValueError(f"Invalid overlap volume {overlap}")
        d.call("file.save_as", path=str(design))
        exported = d.call("file.export", path=str(iges))
        if exported.get("warnings") or not iges.stat().st_size:
            raise ValueError(exported)
        print("Saved", design, iges, flush=True)
    checks = {}
    for path in (design, iges):
        with sc.headless(design=str(path) if path == design else None, **opts) as d:
            if path == iges:
                insert(d, path, "ReadResult")
            body, = measure(d, 1)
            if (body["kernel"] != result["kernel"]
                    or not math.isclose(body["volume_mm3"], volume, rel_tol=1e-6)):
                raise ValueError((path, body))
            checks[path.name] = body
            print("Reopened", path, body["kernel"], body["volume_mm3"], "mm³", flush=True)
    data = dict(input_sha256=hashes, inputs=inputs, operation=operation, target=target,
                tool=tool, result=result, overlap_mm3=overlap, reopened=checks)
    with report.open("x", encoding="utf-8") as log:
        json.dump(data, log, indent=2, allow_nan=False)
        log.write("\n")
