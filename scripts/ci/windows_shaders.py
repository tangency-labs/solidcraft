#!/usr/bin/env python3
"""Does this change reach what the shader tests on Windows (D3D12 with FXC) exercise?

    python3 -I scripts/ci/windows_shaders.py --base BASE_SHA --head HEAD_SHA

Prints `windows_shaders=true` or `windows_shaders=false`, and the reason on stderr. The tests compile
SolidCraft's shaders with FXC and draw headless pictures (crates/gpu); they open no window and build
neither the app nor the interface. So they run for a change of:
  1. the graphics crates, any shader, the toolchain or Cargo's settings (PATHS);
  2. the locked graphics packages (LOCK), or a line about wgpu or naga in any Cargo.toml;
  3. the job that runs them, or the `env` every job gets, in ci.yml (comments don't count), or this script.
Anything that can't be read or compared runs them. The nightly runs them whatever changed.
"""
import argparse
import re
import subprocess
import sys

CI = ".github/workflows/ci.yml"
JOB = "windows-fxc"
PATHS = re.compile(
    r"crates/(gpu|viewport-gpu|viewport|render|color)/|crates/doc/src/gpu_plan\.rs$|.*\.wgsl$"
    r"|rust-toolchain|\.cargo/|scripts/ci/windows_shaders\.py$"
)
LOCK = re.compile(r'^[ +-]name = "(wgpu[a-z_-]*|naga|windows[a-z_-]*|d3d12|gpu-allocator)"', re.M)
MANIFEST = re.compile(r"^(\+(?!\+\+ )|-(?!-- )).*(wgpu|naga)", re.M)


def git(*args):
    return subprocess.run(["git", *args], capture_output=True, check=True).stdout.decode(errors="replace")


def block(text, start):
    """The lines from `start` to the next line indented no deeper, without comments and blank lines."""
    lines = text.splitlines()
    if lines.count(start) != 1:
        raise ValueError(f"{CI}: expected one line {start!r}, found {lines.count(start)}")
    depth = len(start) - len(start.lstrip())
    out = [start]
    for line in lines[lines.index(start) + 1 :]:
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if len(line) - len(line.lstrip()) <= depth:
            break
        out.append(line)
    return out


def reason(base, head):
    """Why the tests run, or None."""
    base = git("merge-base", base, head).strip()
    names = [n for n in git("diff", "--no-renames", "--name-only", "-z", base, head).split("\0") if n]
    for name in names:
        if PATHS.match(name):
            return name
    if "Cargo.lock" in names and LOCK.search(git("diff", base, head, "--", "Cargo.lock")):
        return "Cargo.lock: a graphics package"
    manifests = [n for n in names if n == "Cargo.toml" or n.endswith("/Cargo.toml")]
    if manifests and MANIFEST.search(git("diff", "--no-renames", base, head, "--", *manifests)):
        return "a Cargo.toml line about wgpu or naga"
    if CI in names:
        old, new = git("show", f"{base}:{CI}"), git("show", f"{head}:{CI}")
        for start in (f"  {JOB}:", "env:"):
            if block(old, start) != block(new, start):
                return f"{CI}: {start.strip()}"
    return None


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--base", required=True)
    p.add_argument("--head", required=True)
    a = p.parse_args()
    try:
        why = reason(a.base, a.head)
    except (subprocess.CalledProcessError, ValueError, OSError) as e:
        why = f"the change can't be read ({e})"
    print(f"Shader tests on Windows: {why or 'nothing they exercise changed'}", file=sys.stderr)
    print(f"windows_shaders={'true' if why else 'false'}")


if __name__ == "__main__":
    main()
