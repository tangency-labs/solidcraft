#!/usr/bin/env python3
"""Publish (or dry-run) the vendored SolidCore kernel's crates.io crates.

The crates published are the `solidcore` facade and every workspace crate it needs on crates.io,
read from `cargo metadata` at run time: its normal and build dependencies that are workspace path
dependencies, followed transitively, plus dev-dependencies that carry a version (a path
dev-dependency without one is dropped when packaging). They are listed dependencies first.

No package list is written down anywhere, so a crate added under solidcore/crates/ that a
published crate depends on is published with it, and CI's publish dry run, which merges the PR
onto today's main before it runs this script, never sees a list older than main's crates.

Run from solidcore/ (the workspace root). Arguments after the script name go to `cargo publish`:
    python3 -I ../scripts/ci/solidcore_publish.py --locked --dry-run
    python3 -I ../scripts/ci/solidcore_publish.py --list      # print the crates, one per line
"""

import json
import subprocess
import sys

ROOTS = ("solidcore",)


def publish_order(metadata, roots=ROOTS):
    """The workspace crates `roots` need on crates.io, each after the crates it depends on."""
    members = set(metadata["workspace_members"])
    by_name = {p["name"]: p for p in metadata["packages"] if p["id"] in members}
    missing = [r for r in roots if r not in by_name]
    if missing:
        raise ValueError(f"not a workspace member: {', '.join(missing)}")

    def needs(package):
        deps = set()
        for dep in package["dependencies"]:
            if not dep.get("path") or dep["name"] not in by_name:
                continue
            if dep["kind"] == "dev" and dep["req"] == "*":
                continue
            deps.add(dep["name"])
        return sorted(deps)

    order, done, visiting = [], set(), []

    def visit(name):
        if name in done:
            return
        if name in visiting:
            cycle = " -> ".join(visiting[visiting.index(name):] + [name])
            raise ValueError(f"dependency cycle: {cycle}")
        package = by_name[name]
        if package.get("publish") == []:
            via = visiting[-1] if visiting else "the root list"
            raise ValueError(f"{name} has publish = false, but {via} needs it on crates.io")
        visiting.append(name)
        for dep in needs(package):
            visit(dep)
        visiting.pop()
        done.add(name)
        order.append(name)

    for root in roots:
        visit(root)
    return order


def main(argv):
    raw = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        check=True,
        stdout=subprocess.PIPE,
    ).stdout
    try:
        order = publish_order(json.loads(raw))
    except ValueError as err:
        print(f"::error::solidcore_publish.py: {err}", file=sys.stderr)
        return 1
    if argv == ["--list"]:
        print("\n".join(order))
        return 0
    cmd = ["cargo", "publish"]
    for name in order:
        cmd += ["-p", name]
    cmd += argv
    print("+ " + " ".join(cmd), flush=True)
    return subprocess.run(cmd, check=False).returncode


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
