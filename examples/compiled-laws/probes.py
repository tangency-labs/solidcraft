"""Reopen files and probe fitted solids in independent adapter processes."""
import argparse
import json
from pathlib import Path
import subprocess
import time

from exchange import make_recipe
from reference import reference


def probe(exe, root, case, values, operation, timeout):
    folder = root / case
    data = json.dumps(make_recipe(case, values), allow_nan=False)
    expected = reference(case, values)
    started = time.monotonic()
    with (folder / f"probe-{operation}.log").open("x", encoding="utf-8") as log:
        try:
            status = subprocess.run(
                [exe, data, str(expected), operation], cwd=folder, timeout=timeout,
                stdout=log, stderr=subprocess.STDOUT, check=False,
            ).returncode
        except subprocess.TimeoutExpired:
            print(f"Exceeded {timeout} seconds", file=log)
            status = "timeout"
    result = dict(case=case, operation=operation, exit=status, seconds=time.monotonic() - started)
    print(json.dumps(result), flush=True)
    return status != 0


def main():
    cases = json.loads(Path(__file__).with_name("cases.json").read_text(encoding="utf-8"))
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--group", choices=["exchange", "model", "all"], default="all")
    args = parser.parse_args()
    exe = args.exe.resolve(strict=True)
    failed = False
    if args.group != "exchange":
        for operation in ("ray", "rigid", "cavity", "cap"):
            for case in (["S1"] if operation == "cap" else ["T1", "S1"]):
                failed |= probe(exe, args.root, case, cases[case], operation, args.timeout)
    if args.group != "model":
        for case, values in cases.items():
            for operation in ("igs", "step"):
                failed |= probe(exe, args.root, case, values, operation, args.timeout)
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
