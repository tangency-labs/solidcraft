#!/usr/bin/env python3
"""Run independent read-only repository checks and CI self-tests in parallel.

Replaces dozens of sequential steps in `.github/workflows/ci.yml`'s
`Format and repository checks` job without dropping or weakening any check.
Every check runs to completion; any non-zero exit fails the run after printing
its full output.
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import glob
import os
from pathlib import Path
import subprocess
import sys
import time
from typing import NamedTuple


class Check(NamedTuple):
    name: str
    cmd: list[str]


class CheckResult(NamedTuple):
    name: str
    returncode: int
    seconds: float
    stdout: str
    stderr: str


def repo_root() -> Path:
    return Path(__file__).resolve().parents[2]


def default_xtask_binary(root: Path) -> Path:
    target_dir = os.environ.get("CARGO_TARGET_DIR")
    base = Path(target_dir) if target_dir else root / "target"
    if not base.is_absolute():
        base = root / base
    exe = "xtask.exe" if os.name == "nt" else "xtask"
    return base / "debug" / exe


def xtask_checks(xtask_bin: Path) -> list[Check]:
    """Read-only xtask checks ordered heaviest-first so stragglers start early."""
    x = str(xtask_bin)
    return [
        Check("ui-containers", [x, "ui-containers"]),
        Check("app-geometry", [x, "app-geometry"]),
        Check("layers", [x, "layers"]),
        Check("lists", [x, "lists"]),
        Check("maths-copies", [x, "maths-copies"]),
        Check("package-includes", [x, "package-includes"]),
        Check("icons", [x, "icons"]),
        Check("assets", [x, "assets"]),
        Check("licences", [x, "licences", "--check"]),
        Check("mesh-decisions", [x, "mesh-decisions"]),
        Check("raw-files", [x, "raw-files"]),
        Check("ui-modules", [x, "ui-modules"]),
        Check("i18n", [x, "i18n", "--check", "--no-registry"]),
        Check("ui-text-ids", [x, "ui-text-ids"]),
        Check("skills", [x, "skills"]),
    ]


def script_checks(root: Path, python: str = sys.executable) -> list[Check]:
    """CI Python, shell, drawing fixture, and Node bot self-tests, heaviest-first."""
    checks: list[Check] = [
        Check("test_early_tests", [python, "-I", "scripts/ci/test_early_tests.py"]),
        Check("test_warm_target", [python, "-I", "scripts/ci/test_warm_target.py"]),
        Check("test_main_merge", [python, "-I", "scripts/ci/test_main_merge.py"]),
        Check("test_merge_main", [python, "-I", "scripts/ci/test_merge_main.py"]),
        Check("test_affected", [python, "-I", "scripts/ci/test_affected.py"]),
        Check("test_windows_shaders", [python, "-I", "scripts/ci/test_windows_shaders.py"]),
        Check("test_solidcore_result", [python, "-I", "scripts/ci/test_solidcore_result.py"]),
        Check("test_release_pr", [python, "-I", "scripts/ci/test_release_pr.py"]),
        Check("test_names_macos", [python, "-I", "scripts/ci/test_names_macos.py"]),
        Check("test_solidcore_publish", [python, "-I", "scripts/ci/test_solidcore_publish.py"]),
        Check("test_run_repo_checks", [python, "-I", "scripts/ci/test_run_repo_checks.py"]),
        Check("test-format-pending", ["bash", "scripts/test-format-pending.sh"]),
        Check("test-result-versions-pending", ["bash", "scripts/test-result-versions-pending.sh"]),
    ]
    for rel in (
        "tests/fixtures/w23a-drawing-updates/validate.py",
        "tests/fixtures/w23-assembly-sheet/validate.py",
    ):
        if (root / rel).is_file():
            checks.append(Check(Path(rel).parent.name, [python, "-I", rel]))

    node_tests: list[str] = []
    for pattern in (
        "scripts/claim/*.test.js",
        "scripts/triage/*.test.js",
        "scripts/pr-checks/*.test.js",
    ):
        node_tests.extend(sorted(glob.glob(str(root / pattern))))
    if node_tests:
        rel_tests = [os.path.relpath(p, root) for p in node_tests]
        checks.append(Check("bot-node-tests", ["node", "--test", *rel_tests]))
    return checks


def run_one(check: Check, cwd: Path, env: dict[str, str]) -> CheckResult:
    t0 = time.monotonic()
    proc = subprocess.run(
        check.cmd,
        cwd=str(cwd),
        env=env,
        capture_output=True,
        text=True,
    )
    return CheckResult(
        name=check.name,
        returncode=proc.returncode,
        seconds=time.monotonic() - t0,
        stdout=proc.stdout,
        stderr=proc.stderr,
    )


def run_parallel(
    checks: list[Check],
    *,
    cwd: Path,
    env: dict[str, str],
    jobs: int,
) -> list[CheckResult]:
    results: list[CheckResult] = []
    max_workers = max(1, min(jobs, len(checks) or 1))
    with ThreadPoolExecutor(max_workers=max_workers) as pool:
        future_map = {pool.submit(run_one, c, cwd, env): c for c in checks}
        for fut in as_completed(future_map):
            results.append(fut.result())
    order = {c.name: i for i, c in enumerate(checks)}
    results.sort(key=lambda r: order[r.name])
    return results


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--phase",
        choices=("xtask", "scripts", "all"),
        default="all",
        help="Which group of checks to run.",
    )
    parser.add_argument(
        "--xtask",
        type=Path,
        default=None,
        help="Path to the compiled xtask binary (default: ${CARGO_TARGET_DIR:-target}/debug/xtask).",
    )
    parser.add_argument(
        "--jobs",
        type=int,
        default=os.cpu_count() or 4,
        help="Maximum checks to run concurrently (default: CPU count).",
    )
    args = parser.parse_args(argv)

    root = repo_root()
    env = os.environ.copy()
    env["CARGO_MANIFEST_DIR"] = str(root / "xtask")

    checks: list[Check] = []
    if args.phase in ("xtask", "all"):
        xtask_bin = args.xtask or default_xtask_binary(root)
        if not xtask_bin.is_file():
            print(f"error: xtask binary not found at {xtask_bin}", file=sys.stderr)
            return 2
        checks.extend(xtask_checks(xtask_bin))
    if args.phase in ("scripts", "all"):
        checks.extend(script_checks(root))

    cpus = os.cpu_count() or 4
    effective_jobs = max(1, min(args.jobs, len(checks) or 1))
    # Cap inner thread pools when multiple internally-parallel checks run concurrently so we keep
    # CPU cores saturated without N*N thread oversubscription thrashing caches.
    if args.phase == "xtask" and effective_jobs > 1:
        effective_jobs = min(effective_jobs, max(2, cpus // 2))
        env.setdefault("SOLIDCRAFT_XTASK_THREADS", str(max(1, cpus // effective_jobs)))
    elif args.phase in ("scripts", "all") and effective_jobs > 1:
        if args.phase == "scripts":
            effective_jobs = min(effective_jobs, max(2, (cpus * 3 + 3) // 4))
        env.setdefault("SOLIDCRAFT_XTASK_THREADS", str(max(1, cpus // 2)))
        env.setdefault("SOLIDCRAFT_TEST_WORKERS", str(max(2, cpus // 2)))

    t0 = time.monotonic()
    results = run_parallel(checks, cwd=root, env=env, jobs=effective_jobs)
    wall = time.monotonic() - t0

    failed = [r for r in results if r.returncode != 0]
    for r in results:
        tag = "PASS" if r.returncode == 0 else f"FAIL({r.returncode})"
        print(f"[{tag:>8} {r.seconds:5.2f}s] {r.name}", flush=True)
    print(
        f"Summary ({args.phase}): {len(results) - len(failed)}/{len(results)} passed in {wall:.2f}s "
        f"(jobs={args.jobs})",
        flush=True,
    )

    if failed:
        for r in failed:
            print(f"::group::FAILED: {r.name} (exit {r.returncode})", flush=True)
            if r.stdout:
                print(r.stdout, end="" if r.stdout.endswith("\n") else "\n", flush=True)
            if r.stderr:
                print(r.stderr, end="" if r.stderr.endswith("\n") else "\n", file=sys.stderr, flush=True)
            print("::endgroup::", flush=True)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
