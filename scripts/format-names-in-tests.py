#!/usr/bin/env python3
"""Lists the tests that break once the pending file-format changes are folded into a version.

    python3 -I scripts/format-names-in-tests.py

A test can make "a file from before this change" by leaving the change's name off `format_pending`.
That works only while the change is pending: after the fold the current format includes it, so the
file is no longer older and the change's step never runs. A test that also gives the file an older
format, as `v["format"] = json!(DRAWING.format_string(39))`, goes on working.

Prints file and line of each test that names a pending change beside the pending list and sets no
format itself, and exits with 1 if there is one. scripts/fold-format-pending.sh runs it before it
moves anything. It reads the text, not the types, so look at each line it prints.
"""
import re
import subprocess
import sys
from pathlib import Path

FUNCTION = re.compile(r"^(\s*)(?:pub(?:\([a-z]+\))? )?fn (\w+)")
TEST_FILE = re.compile(r"(^|/)tests?/|_tests?\.rs$|(^|/)tests\.rs$")
TEST_MODULE = re.compile(r"^(pub\(crate\) )?mod tests?\b.*\{")
# A format the test sets: by number, or by any value but the current one.
OLDER_FORMAT = re.compile(
    r"format_string\(\s*\d"
    r'|\["format"\]\s*=(?!.*(?:current\(\)|\bFORMAT\b))'
    r'|"format\\?":(?!.*(?:current\(\)|\bFORMAT\b))'
)


def git(root, *args):
    out = subprocess.run(["git", "-C", str(root), *args], capture_output=True, text=True)
    if out.returncode > 1:  # 1: git grep found nothing
        raise SystemExit(f"git {args[0]}: {out.stderr.strip()}")
    return out.stdout


def pending_names(root):
    build = (root / "crates/doc/build.rs").read_text(encoding="utf-8")
    folders = re.findall(r'Family \{ folder: "([^"]*)"', build)
    if not folders:
        raise SystemExit("FAMILIES not found in crates/doc/build.rs")
    return sorted(f.stem for d in folders for f in (root / "crates/doc" / d / "pending").glob("*.rs"))


def in_tests(path, text, named):
    """(line number, function, line) of each place in `text` that breaks."""
    lines = text.split("\n")
    first = 0 if TEST_FILE.search(path) else next((i for i, l in enumerate(lines) if TEST_MODULE.match(l)), len(lines))
    found, start, end = [], None, ""
    for i, line in enumerate(lines):
        if start is None and (f := FUNCTION.match(line)):
            start, end, name = i, f[1] + "}", f[2]
        if start is None or line != end:
            continue
        body = [l for l in lines[start : i + 1] if not l.lstrip().startswith("//")]
        code = "\n".join(body)
        if start >= first and re.search("format_pending|pending_names", code) and not OLDER_FORMAT.search(code):
            places = range(start, i + 1)
            found += [(n + 1, name, lines[n].strip()) for n in places if named.search(lines[n]) and not lines[n].lstrip().startswith("//")]
        start = None
    return found


def breaks(root):
    names = pending_names(root)
    if not names:
        return []
    quoted = '"(' + "|".join(map(re.escape, names)) + ')"'
    # A change's name can also be a constant that the tests use.
    constant = re.compile(r"const (\w+): &(?:'static )?str = " + quoted)
    constants = sorted({m[1] for m in constant.finditer(git(root, "grep", "-hE", quoted, "--", "*.rs"))})
    pattern = quoted + (r"|\b(" + "|".join(constants) + r")\b" if constants else "")
    files = git(root, "grep", "-lE", pattern, "--", "*.rs").splitlines()
    named = re.compile(pattern)
    return [(f, *hit) for f in files for hit in in_tests(f, (root / f).read_text(encoding="utf-8"), named)]


def main():
    found = breaks(Path(git(".", "rev-parse", "--show-toplevel").strip()))
    for path, line, name, text in found:
        print(f"{path}:{line}: {name}: {text}")
    if found:
        print('These tests leave out a pending change and break once it is folded: give their file an older "format" first.')
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
