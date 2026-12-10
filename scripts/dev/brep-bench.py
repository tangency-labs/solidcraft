#!/usr/bin/env python3
"""brep-bench on this checkout, on the kernel the router asks first (local, not CI).

    python3 scripts/dev/brep-bench.py BENCH KERNEL [--case PREFIX] [--timeout S] [--skip CASE]... [--loopback-operations] [--check]

BENCH is a checkout of brep-bench (https://github.com/bmander/brep-bench, MIT OR Apache-2.0),
KERNEL `solidcore` or a kernel the router builds in (`loopback`). This is the brep-bench row
of the kernel layer's comparison table (docs/design/kernel-layer.md section 8, "One comparison
table"; section 12 step 13).

The bench's own SolidCraft runner (BENCH/kernels/solidcraft) builds each case through the
`solidcraft-kernel` crate (and, for some cases, through solidcore-ops beneath it) and writes the
solid as STEP with solidcore's writer; the bench measures the file against its closed-form
answers. The runner pins a SolidCraft release; this script copies the bench to
target/brep-bench/KERNEL/, points the runner's SolidCraft dependencies at this checkout (with
`backend-loopback` on for the loopback), builds it without LTO, and runs the bench's harness on
it with SOLIDCRAFT_KERNEL=KERNEL, so every case built through the kernel crate goes through the
router and the kernel it asks first, conversions included. Results:
target/brep-bench/KERNEL/results/solidcraft.json, as the bench writes them.

A case the runner builds on solidcore-ops goes around the router: it is solidcore's whatever
KERNEL is. Compare two runs case by case (`--compare A.json B.json`) to see what the kernel
changed.

--loopback-operations (loopback only) also registers the loopback's operations as the kernel the
router asks first (SOLIDCRAFT_LOOPBACK_OPERATIONS=1), so the cases take a registered kernel's
whole path, as the naming corpus's `cargo xtask naming-corpus --loopback-operations` does.

--check only checks that the runner builds against this checkout.

--skip CASE (`fill/coons-patch-of-four-lines`, repeatable) leaves that case's implementation out
of the runner: for a case written to an older SolidCraft API that no longer builds here (the
runner pins a release). The bench then reports it as not run.
"""

import json
import os
import re
import shutil
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

# The runner's SolidCraft dependencies, by this workspace's path for each.
PATHS = {
    "solidcraft-kernel": "crates/kernel",
    "solidcraft-geom": "crates/geom",
    "solidcore": "solidcore/crates/solidcore",
    "solidcore-record": "solidcore/crates/solidcore-record",
    "solidcore-ops": "solidcore/crates/solidcore-ops",
    "solidcore-convert": "solidcore/crates/solidcore-convert",
    "solidcore-tess": "solidcore/crates/solidcore-tess",
    "solidcore-step": "solidcore/crates/solidcore-step",
}

# The kernels the router builds in, and the kernel crate's feature each needs.
FEATURES = {"solidcore": [], "loopback": ["backend-loopback"]}

# The profile the runner is built with: release speed, no LTO (LTO needs far more memory and
# measures nothing the kernel does).
PROFILE = "brep-bench"


def usage(why):
    print(f"brep-bench: {why}\n\n{__doc__}", file=sys.stderr)
    sys.exit(2)


def rewrite_manifest(path, kernel):
    """The runner's Cargo.toml with its SolidCraft dependencies on this checkout."""
    text = open(path, encoding="utf-8").read()
    for name, rel in PATHS.items():
        features = FEATURES[kernel] if name == "solidcraft-kernel" else []
        dep = f'{name} = {{ path = "{os.path.join(ROOT, rel)}"'
        dep += f", features = {json.dumps(features)} }}" if features else " }"
        text, n = re.subn(rf"^{re.escape(name)}\s*=\s*\{{[^}}\n]*\}}", dep, text, flags=re.M)
        if n != 1:
            sys.exit(f"brep-bench: the runner's Cargo.toml names {name} {n} times, not once: the runner changed")
    text += f'\n[profile.{PROFILE}]\ninherits = "release"\nlto = false\n'
    # Its own workspace: never this checkout's.
    if "[workspace]" not in text:
        text += "\n[workspace]\n"
    open(path, "w", encoding="utf-8").write(text)


def prepare(bench, kernel, skip=()):
    """A copy of the bench whose SolidCraft runner builds against this checkout."""
    out = os.path.join(ROOT, "target", "brep-bench", kernel)
    if os.path.isdir(out):
        # Keep the runner's build (its target dir) between runs; refresh everything else.
        for entry in os.listdir(out):
            if entry != "runner-target":
                p = os.path.join(out, entry)
                shutil.rmtree(p) if os.path.isdir(p) and not os.path.islink(p) else os.remove(p)
    os.makedirs(out, exist_ok=True)
    for entry in os.listdir(bench):
        if entry in (".git", "site", "results"):
            continue
        src, dst = os.path.join(bench, entry), os.path.join(out, entry)
        shutil.copytree(src, dst, ignore=shutil.ignore_patterns("target")) if os.path.isdir(src) else shutil.copy2(src, dst)
    os.makedirs(os.path.join(out, "results"), exist_ok=True)
    runner = os.path.join(out, "kernels", "solidcraft")
    rewrite_manifest(os.path.join(runner, "Cargo.toml"), kernel)
    for case in skip:
        category, _, name = case.partition("/")
        source = os.path.join(runner, "src", "cases", category, name.replace("-", "_") + ".rs")
        if not os.path.isfile(source):
            sys.exit(f"brep-bench: --skip {case}: the runner has no {os.path.relpath(source, runner)}")
        os.remove(source)
    # The runner's Cargo.lock pins the release's crates: let cargo resolve this checkout's.
    lock = os.path.join(runner, "Cargo.lock")
    if os.path.exists(lock):
        os.remove(lock)
    binary = os.path.join(out, "runner-target", PROFILE, "brep-bench-solidcraft")
    # The harness runs the binary we build, and builds nothing itself.
    kernels_json = os.path.join(out, "kernels.json")
    registry = json.load(open(kernels_json, encoding="utf-8"))
    entry = next((k for k in registry["kernels"] if k["name"] == "solidcraft"), None)
    if entry is None:
        sys.exit("brep-bench: the bench lists no solidcraft kernel")
    entry["command"] = [binary]
    entry["version"] = [binary, "--version"]
    entry["binary"] = [binary]
    entry.pop("build", None)
    json.dump(registry, open(kernels_json, "w", encoding="utf-8"), indent=2)
    return out, runner, binary


def build(runner, out):
    env = dict(os.environ, CARGO_TARGET_DIR=os.path.join(out, "runner-target"))
    cmd = ["cargo", "build", "--profile", PROFILE, "--manifest-path", os.path.join(runner, "Cargo.toml")]
    print("brep-bench:", " ".join(cmd), flush=True)
    if subprocess.run(cmd, env=env).returncode != 0:
        sys.exit("brep-bench: the runner does not build against this checkout")


def run(out, kernel, case, timeout, operations):
    env = dict(os.environ, SOLIDCRAFT_KERNEL=kernel)
    if operations:
        env["SOLIDCRAFT_LOOPBACK_OPERATIONS"] = "1"
    cmd = [sys.executable, "-I", os.path.join("harness", "run.py"), "--kernel", "solidcraft", "--timeout", str(timeout)]
    if case:
        cmd += ["--case", case]
    print(f"brep-bench: SOLIDCRAFT_KERNEL={kernel}", " ".join(cmd), flush=True)
    return subprocess.run(cmd, cwd=out, env=env).returncode


def outcomes(path):
    """Each case's outcome in a results file the harness wrote."""
    data = json.load(open(path, encoding="utf-8"))
    cases = data.get("cases", data) if isinstance(data, dict) else data
    if isinstance(cases, dict):
        return {k: (v.get("outcome") or v.get("status")) for k, v in cases.items() if isinstance(v, dict)}
    return {c.get("case") or c.get("id"): (c.get("outcome") or c.get("status")) for c in cases if isinstance(c, dict)}


def compare(a, b):
    """Per outcome, how many cases each run has, and every case whose outcome differs."""
    x, y = outcomes(a), outcomes(b)
    kinds = sorted({str(v) for v in list(x.values()) + list(y.values())})
    print(f"{'outcome':<14}{os.path.basename(os.path.dirname(os.path.dirname(a))) or a:>12}{os.path.basename(os.path.dirname(os.path.dirname(b))) or b:>12}")
    for k in kinds:
        print(f"{k:<14}{sum(str(v) == k for v in x.values()):>12}{sum(str(v) == k for v in y.values()):>12}")
    differ = sorted(c for c in set(x) | set(y) if x.get(c) != y.get(c))
    for c in differ:
        print(f"  {c}: {x.get(c)} -> {y.get(c)}")
    print(f"{len(differ)} of {len(set(x) | set(y))} cases differ")
    return 1 if differ else 0


def main(argv):
    if argv[:1] == ["--compare"]:
        if len(argv) != 3:
            usage("--compare takes two results files")
        return compare(argv[1], argv[2])
    if len(argv) < 2 or any(a.startswith("--") for a in argv[:2]):
        usage("give BENCH and KERNEL first")
    bench, kernel, opts = os.path.abspath(argv[0]), argv[1], argv[2:]
    if kernel not in FEATURES:
        usage(f"no kernel {kernel!r} built into the router (have {', '.join(FEATURES)})")
    if not os.path.isfile(os.path.join(bench, "kernels", "solidcraft", "Cargo.toml")):
        usage(f"{bench} is not a brep-bench checkout with a SolidCraft runner")
    case, timeout, check, skip, operations = "", 60.0, False, [], False
    it = iter(opts)
    for o in it:
        if o == "--case":
            case = next(it, "")
        elif o == "--timeout":
            timeout = float(next(it, "60"))
        elif o == "--check":
            check = True
        elif o == "--skip":
            skip.append(next(it, ""))
        elif o == "--loopback-operations":
            operations = True
        else:
            usage(f"unknown option {o}")
    if operations and kernel != "loopback":
        usage("--loopback-operations is for the loopback")
    out, runner, _ = prepare(bench, kernel, skip)
    build(runner, out)
    if check:
        print("brep-bench: the runner builds against this checkout")
        return 0
    status = run(out, kernel, case, timeout, operations)
    print(f"brep-bench: results in {os.path.join(out, 'results', 'solidcraft.json')}")
    return status


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
