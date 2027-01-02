"""Write the compressed .dep-v0 payloads for the Linux release, after cargo build."""
import json
import os
import re
import subprocess
import sys
import zlib
from graphlib import TopologicalSorter
from pathlib import Path


def parse_tree(lines):
    """Keep edges even when Cargo prints a previously expanded subtree as (*)."""
    graph = {}
    stack = []
    for line in lines:
        if not line:
            continue
        row = line.removesuffix(" (*)").replace(" (proc-macro)", "")
        match = re.fullmatch(r"(\d+)\|(\S+) v(\S+)(?: \((.+)\))?", row)
        if not match or int(match[1]) > len(stack):
            raise ValueError(f"unexpected cargo tree row: {line}")
        depth, name, version, location = match.groups()
        if not location:
            source = "crates.io"
        elif location.startswith("/"):
            source = "local"
        elif location.startswith("https://"):
            source = "git"
        else:
            raise ValueError(f"unrecognized source for {name}")
        key = (name, version, source)
        graph.setdefault(key, set())
        del stack[int(depth):]
        if stack:
            graph[stack[-1]].add(key)
        stack.append(key)
    return graph


def tree(edges):
    # Match package.sh's two packages in one resolution, including shared features.
    cmd = ["cargo", "tree", "--frozen", "--color", "never", "--prefix", "depth",
           "--format", "|{p}", "--edges", edges, "-p", "solidcraft", "-p", "solidcraft-cli"]
    if os.environ.get("CROSS_TARGET"):
        cmd.extend(["--target", os.environ["CROSS_TARGET"]])
    return parse_tree(subprocess.check_output(cmd, text=True).splitlines())


def reachable(graph, root):
    seen = set()
    todo = [root]
    while todo:
        key = todo.pop()
        if key not in seen:
            seen.add(key)
            todo.extend(graph[key])
    return seen


def payload(graph, runtime, root):
    """Encode cargo-auditable's package array with indices local to this program."""
    keys = sorted(reachable(graph, root))
    indices = {key: i for i, key in enumerate(keys)}
    linked = reachable(runtime, root)
    packages = []
    for key in keys:
        name, version, source = key
        entry = dict(name=name, version=version, source=source)
        if key == root:
            entry["root"] = True
        if key not in linked:
            entry["kind"] = "build"
        if graph[key]:
            entry["dependencies"] = sorted(indices[dep] for dep in graph[key])
        packages.append(entry)
    return zlib.compress(json.dumps({"packages": packages}, separators=(",", ":")).encode())


def write_sections(directory):
    graph = tree("normal,build")
    runtime = tree("normal,no-proc-macro")
    # A cycle cannot be represented in .dep-v0. Never ship an unreadable graph.
    TopologicalSorter(graph).prepare()
    app, = (key for key in graph if key[0] == "solidcraft" and key[2] == "local")
    cli, = (key for key in graph if key[0] == "solidcraft-cli" and key[2] == "local")
    for root in (app, cli):
        (directory / root[0]).write_bytes(payload(graph, runtime, root))
    # The Linux launcher is a std-only bin in the CLI package (bundle_stub.rs).
    # Its process runs the app, but links none of the standalone CLI's libraries.
    launcher = {cli: set()}
    (directory / "solidcraft-cli-bundle").write_bytes(payload(launcher, launcher, cli))


if __name__ == "__main__":
    write_sections(Path(sys.argv[1]))
