#!/usr/bin/env python3
"""Lists the tests that break once the pending file-format changes are folded into a version.

    python3 -I scripts/format-names-in-tests.py

A test can make "a file from before this change" by leaving the change's name off `format_pending`.
That works only while the change is pending: after the fold the current format includes it, so the
file is no longer older and the change's step never runs. A test that also gives the file an older
format, as `v["format"] = json!(DRAWING.format_string(39))`, goes on working.

Prints file and line of each test that names a pending change beside the pending list and gives no
older format number, and exits with 1 if there is one. The number the fold is about to make will do
where the test writes the whole list out. scripts/fold-format-pending.sh runs this before it moves
anything. It reads the text, not the types: a format it can't read counts as none, so look at each
line it prints. One older number excuses the whole test, so a test with two files, only one of them
older, isn't listed.
"""
import re
import subprocess
import sys
from pathlib import Path

FUNCTION = re.compile(r"^(\s*)(?:pub(?:\([a-z]+\))? )?fn (\w+)")
TEST_FILE = re.compile(r"(^|/)tests?/|_tests?\.rs$|(^|/)tests\.rs$")
TEST_MODULE = re.compile(r"^(pub\(crate\) )?mod tests?\b.*\{")
# The numbers a test writes out as its file's format: format_string(39), "solidcraft/98",
# "format": 7, and as a helper's argument (108, &["a-change"]) or r#"108","format_pending":[...]"#.
# A variable or `current() - 1` isn't read, so a test with nothing else is listed.
FORMAT_NUMBER = re.compile(
    r'format_string\(\s*(\d+)|\bsolidcraft[a-z-]*/(\d+)|"format\\?"\]?\s*[:=]\s*(?:json!\()?(\d+)'
    r'|\((\d+), &\[|r#"(\d+)"'
)
# The file's list comes from the changes pending now, which are none after the fold.
LIST_OF_NOW = re.compile(r"pending_names\(|\.retain\(")


def git(root, *args):
    out = subprocess.run(["git", "-C", str(root), *args], capture_output=True, text=True)
    if out.returncode > 1:  # 1: git grep found nothing
        raise SystemExit(f"git {args[0]}: {out.stderr.strip()}")
    return out.stdout


def pending_names(root):
    """{change: the format the fold is about to make of it}"""
    build = (root / "crates/doc/build.rs").read_text(encoding="utf-8")
    families = re.findall(r'Family \{ folder: "([^"]*)", base: (\d+)', build)
    if not families:
        raise SystemExit("FAMILIES not found in crates/doc/build.rs")
    names = {}
    for folder, base in families:
        path = root / "crates/doc" / folder
        last = max([int(base), *(int(v.name[1:]) for v in path.glob("v*") if v.name[1:].isdigit())])
        names.update({f.stem: last + 1 for f in sorted((path / "pending").glob("*.rs"))})
    return names


def functions(lines):
    """(first line, last line, name) of each function that isn't inside another one."""
    start, end, name = None, "", ""
    for i, line in enumerate(lines):
        if start is None and (f := FUNCTION.match(line)):
            if line.rstrip().endswith("}"):
                yield i, i, f[2]
            elif not line.rstrip().endswith(";"):
                start, end, name = i, f[1], f[2]
        elif start is not None and line == end + "}":
            yield start, i, name
            start = None
        elif start is not None and line.startswith(end + ")") and line.rstrip().endswith(";"):
            start = None  # a trait's function without a body, its parameters on lines of their own


def in_tests(path, text, named, makes):
    """(line number, function, line) of each place in `text` that breaks."""
    lines = text.split("\n")
    first = 0 if TEST_FILE.search(path) else next((i for i, l in enumerate(lines) if TEST_MODULE.match(l)), len(lines))
    found = []
    for start, end, name in functions(lines):
        body = [(n, lines[n]) for n in range(start, end + 1) if not lines[n].lstrip().startswith("//")]
        code = "\n".join(l for _, l in body)
        if start < first or not re.search("format_pending|pending_names", code):
            continue
        numbers = [int(next(filter(None, m.groups()))) for m in FORMAT_NUMBER.finditer(code)]
        # The number the fold is about to make holds only with a list of the test's own.
        most = 1 if LIST_OF_NOW.search(code) else 0
        for n, line in body:
            if any(not any(number + most <= makes[m[0]] for number in numbers) for m in named.finditer(line)):
                found.append((n + 1, name, line.strip()))
    return found


def breaks(root):
    names = pending_names(root)
    if not names:
        return []
    quoted = '"(' + "|".join(map(re.escape, names)) + ')"'
    # A change's name can also be a constant that the tests use.
    constant = re.compile(r"const (\w+): &(?:'static )?str = " + quoted)
    constants = {m[1]: names[m[2]] for m in constant.finditer(git(root, "grep", "-hE", quoted, "--", "*.rs"))}
    pattern = quoted + (r"|\b(" + "|".join(sorted(constants)) + r")\b" if constants else "")
    files = git(root, "grep", "-lE", pattern, "--", "*.rs").splitlines()
    named = re.compile(pattern)
    makes = {f'"{name}"': number for name, number in names.items()} | constants
    return [(f, *hit) for f in files for hit in in_tests(f, (root / f).read_text(encoding="utf-8"), named, makes)]


def main():
    found = breaks(Path(git(".", "rev-parse", "--show-toplevel").strip()))
    for path, line, name, text in found:
        print(f"{path}:{line}: {name}: {text}")
    if found:
        print('These tests leave out a pending change and break once it is folded: give their file an older "format" first.')
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
