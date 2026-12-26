#!/usr/bin/env python3
"""Does a change of ci.yml concern the Windows jobs (app build, startup, D3D12 shaders)?

    python3 -I scripts/ci/windows_ci_change.py --base BASE_SHA --head HEAD_SHA

Prints `true` or `false`, and the reason on stderr. Select checks asks this for a merge group or batch;
the paths of the app and the graphics code are its own `windows_paths`. True when, between the merge base
and HEAD, one of these changed:
  1. in ci.yml, the text of a Windows job, comments included, or the `on`, `env`, `defaults` or `permissions`
     every job gets;
  2. in ci.yml, what decides whether they run: `windows_paths`, the merge group's part of Select checks,
     any other line there that names Windows or the group's commits, and the `ci` job's lines about Windows
     (comments don't count);
  3. a repository action or script that a Windows job uses, or this script.
Blocks are found by name and compared as text, wherever they stand in the file. A block that isn't found
exactly once, or a change that can't be read, is `true`.
"""
import argparse
import re
import subprocess
import sys

CI = ".github/workflows/ci.yml"
SELF = "scripts/ci/windows_ci_change.py"
JOBS = ("windows-fxc", "windows-build", "windows-startup")
TOP = ("on", "env", "defaults", "permissions")
# Top-level blocks and jobs a workflow may lack; the others must be there.
OPTIONAL = {"defaults"}
USES = re.compile(r"(?:\./)?((?:\.github/actions|scripts|tools)/[A-Za-z0-9_./-]+)")


def git(*args):
    return subprocess.run(["git", *args], capture_output=True, check=True).stdout.decode()


def block(lines, name, depth):
    """The lines of `name:` at this indentation, up to the next line indented no deeper, or None."""
    start = re.compile(rf"^ {{{depth}}}{re.escape(name)}:(\s|$)")
    at = [i for i, line in enumerate(lines) if start.match(line)]
    if not at:
        return None
    if len(at) > 1:
        raise ValueError(f"{name}: found {len(at)} times")
    out = [lines[at[0]]]
    for line in lines[at[0] + 1 :]:
        if line.strip() and len(line) - len(line.lstrip()) <= depth:
            break
        out.append(line)
    return "\n".join(out).rstrip()


def between(text, start, end, what):
    """The text from the only match of `start` to the first match of `end` after it."""
    found = re.findall(rf"^{start}\n.*?^{end}", text, re.M | re.S)
    if len(found) != 1:
        raise ValueError(f"{what}: found {len(found)} times")
    return found[0]


def parts(text):
    """What of ci.yml concerns the Windows jobs, by name."""
    lines = text.splitlines()
    out = {}
    for name in TOP:
        found = block(lines, name, 0)
        out[name] = found and "\n".join(x for x in found.split("\n") if x.strip() and not x.lstrip().startswith("#"))
    for name in JOBS + ("changes", "ci"):
        out[name] = block(lines, name, 2)
    for name, found in out.items():
        if found is None and name not in OPTIONAL:
            raise ValueError(f"{name}: not found")
    changes, ci = ([x for x in out.pop(n).split("\n") if x.strip() and not x.lstrip().startswith("#")] for n in ("changes", "ci"))
    text = "\n".join(changes)
    out["windows_paths"] = between(text, r" {10}windows_paths\(\) \{", r" {10}\}$", "windows_paths")
    out["the merge group's selection"] = between(text, r' {10}elif \[ "\$EVENT_NAME" = merge_group \]; then', r" {10}elif ", "the merge group's selection")
    out["lines about Windows in Select checks"] = [x for x in changes if re.search(r"windows|GROUP_(BASE|HEAD)_SHA", x, re.I)]
    out["lines about Windows in ci"] = [x for x in ci if re.search("windows", x, re.I)]
    return out


def reason(base, head):
    """Why the Windows jobs run, or None."""
    base = git("merge-base", base, head).strip()
    names = [n for n in git("diff", "--no-renames", "--name-only", "-z", base, head).split("\0") if n]
    if SELF in names:
        return SELF
    old, new = parts(git("show", f"{base}:{CI}")), parts(git("show", f"{head}:{CI}"))
    for name in new:
        if old[name] != new[name]:
            return f"{CI}: {name}"
    used = {u.rstrip("/.") for job in JOBS for u in USES.findall(new[job])}
    for name in names:
        if any(name == u or name.startswith(u + "/") for u in used):
            return name
    return None


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--base", required=True)
    p.add_argument("--head", required=True)
    a = p.parse_args()
    try:
        why = reason(a.base, a.head)
    except (subprocess.CalledProcessError, ValueError, OSError) as e:
        why = f"the change can't be compared ({e})"
    print(f"Windows jobs, for ci.yml and what they use: {why or 'nothing about them changed'}", file=sys.stderr)
    print("true" if why else "false")


if __name__ == "__main__":
    main()
