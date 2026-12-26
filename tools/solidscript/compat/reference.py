#!/usr/bin/env python3
"""Exercise an external Partdown 3 Markdown reference without vendoring its examples.

Build solidscript-lab first. Supply --sc-source to additionally pack and check
each complete file. Use --reopen to build the cache, compare the source bytes
and check the saved package. Add --fragments for wrapped feature examples and their
preceding setup. Only explicitly named --asset NAME=FILE inputs are read.
Exit 0 if all requested checks passed, 1 on errors, 2 if resources were missing.

--inventory compares inline and fenced code with coverage.tsv, without building.
native-tested identifies a positive native regression test for that scope, not
a guarantee for every option combination. partial means limited or unverified
native behavior. parsed-only gives no native semantics. Reference labels include
standalone mentions and do not prove a specific call signature.
"""

import argparse
from collections import Counter, defaultdict
import csv
from dataclasses import dataclass
from pathlib import Path
import posixpath
import re
import subprocess
import sys
import tempfile
import zipfile
from textwrap import dedent


@dataclass
class Example:
    line: int
    name: str
    complete: bool
    source: str
    setup: tuple[int, str] | None = None


PREFIX = 'partdown 3\npart "Fragment" {\n'
SUFFIX = "\n}\n"
CONTINUATION = re.compile(r"\b(?:continues|extends|builds on) (?:this|the following) (?:part|model|example)", re.I)
FEATURE = re.compile(r"^([a-z_][a-z0-9_]*)\s*=\s*([a-z_][a-z0-9_]*)\s*\(", re.M)
PLANE = re.compile(r"^sketch\s+\w+\s+on\s+(?:xy|xz|yz)\s*\{", re.M)


def needs_setup(body, setup):
    # A fresh extrusion or loft from an origin plane, or a free-standing
    # sculpt, supplies its own stock unless it references the shared body.
    body = dedent(body)
    for name, _ in FEATURE.findall(dedent(setup)):
        if re.search(r"\b" + re.escape(name) + r"\b", body):
            return True
    feature = FEATURE.search(body)
    if feature is None or feature[2] == "sculpt":
        return False
    return feature[2] not in ("extrude", "loft", "import") or not PLANE.search(body)


# A filename in Markdown is always a logical name. It never becomes a host path.
LABEL = re.compile(r'\x60([a-zA-Z0-9_./-]+\.(?:part|asm))\x60\s*:')
FENCE = re.compile(r'\x60{3}(?:partdown)?')
# Ignore comments and all quoted strings other than import targets. The actual
# language reader remains authoritative for link resolution during pack.
IMPORTS = re.compile(
    r'//[^\n]*|"(?:[^"\\]|\\.)*"|'
    r'\b(?:(?:part|assembly|import|stock)\s*\(|import\s*:)\s*"([^"\\]+)"'
)


def examples(text):
    previous = ""
    body = None
    setup = None
    for n, line in enumerate(text.splitlines(keepends=True), 1):
        if FENCE.fullmatch(line.strip()):
            if body is None:
                opening, body = n, []
                continue
            source = "".join(body)
            complete = bool(re.match(r"\s*partdown\b", source))
            label = LABEL.fullmatch(previous)
            name = label[1] if complete and label else f"example-{opening}.part"
            context = None
            if not complete:
                if CONTINUATION.search(previous):
                    setup = (opening, source)
                elif setup is not None and needs_setup(source, setup[1]):
                    context = setup
                source = PREFIX + source + SUFFIX
            yield Example(opening, name, complete, source, context)
            body = None
            previous = ""
        elif body is not None:
            body.append(line)
        elif line.strip():
            previous = line.strip()
            if previous.startswith("#"):
                setup = None
    if body is not None:
        raise ValueError(f"unclosed code fence at line {opening}")


def dependencies(root, modules, assets):
    found, missing = {}, set()
    pending = [("", root)]
    while pending:
        directory, source = pending.pop()
        for match in IMPORTS.finditer(source):
            name = match[1]
            if name is None:
                continue
            name = posixpath.normpath(posixpath.join(directory, name))
            if name in found or name in missing:
                continue
            if name in modules:
                module, path = modules[name]
                found[name] = path
                pending.append((posixpath.dirname(name), module))
            elif name in assets:
                found[name] = assets[name]
            else:
                missing.add(name)
    return [f"{k}={v}" for k, v in sorted(found.items())], sorted(missing)



# A scope may overlap another one (for instance a shape and a joint can
# share a command name). Only report a missing label if no reviewed scope
# accepts it. Behaviors and evidence come from one compact TSV, never from
# counting occurrences or treating a successful parse as a native build.
TOKEN = re.compile(r'//[^\n]*|"(?:[^"\\]|\\.)*"|[A-Za-z_]\w*|[^\s]')
INLINE = re.compile(r'(?<!\x60)\x60([^\x60\n]+)\x60(?!\x60)')
NAME = re.compile(r'[a-z_][a-z0-9_]*')


def observed_forms(text, cases):
    # Examine whole fences and inline spans separately. Do not interpret the
    # same backticks both as a fence and as part of an inline expression.
    inline = []
    in_fence = False
    for line in text.splitlines():
        if FENCE.fullmatch(line.strip()):
            in_fence = not in_fence
        elif not in_fence:
            inline.extend(INLINE.findall(line))
    snippets = [case.source for case in cases] + inline
    local, parameters, identifiers = set(), set(), set()
    calls = {}
    loose = set()
    for snippet in snippets:
        tokens = [s for s in TOKEN.findall(snippet) if not s.startswith(('"', '//'))]
        if len(tokens) >= 2 and tokens[1] == ":" and NAME.fullmatch(tokens[0]):
            loose.add(tokens[0])
        # A label within a map or a pose isn't a keyword on the outer call.
        stack = []
        for i, token in enumerate(tokens):
            previous = tokens[i - 1] if i else ""
            if NAME.fullmatch(token):
                identifiers.add(token)
                if previous == "param":
                    parameters.add(token)
            if token in ("(", "[", "{"):
                name = previous if token == "(" and NAME.fullmatch(previous) else None
                stack.append(name)
                if name is not None:
                    calls.setdefault(name, set())
            elif token in (")", "]", "}"):
                if stack:
                    stack.pop()
            elif token == ":" and stack and stack[-1] and NAME.fullmatch(previous):
                calls[stack[-1]].add(previous)
            elif token == "formula" and i >= 3 and previous == "=" and tokens[i - 3] == "let":
                local.add(tokens[i - 2])
    for name in local:
        calls.pop(name, None)
    return calls, loose, identifiers, parameters


def inventory(text, cases):
    calls, loose, identifiers, parameters = observed_forms(text, cases)
    with Path(__file__).with_name("coverage.tsv").open(encoding="utf-8", newline="") as stream:
        rows = list(csv.DictReader(stream, delimiter="\t"))
    known = set()
    reviewed = defaultdict(set)
    for row in rows:
        options = set((row["native_options"] + " " + row["unverified_options"]).split()) - {"-"}
        for name in row["forms"].split():
            known.add(name)
            reviewed[name].update(options)

    counts = Counter()
    output = csv.writer(sys.stdout, delimiter="\t", lineterminator="\n")
    output.writerow(["scope", "form", "status", "native_options", "unverified_options",
                     "reference_token", "reference_labels", "evidence_or_limit"])
    for row in rows:
        for name in row["forms"].split():
            counts[row["status"]] += 1
            options = set((row["native_options"] + " " + row["unverified_options"]).split()) - {"-"}
            seen = "call" if name in calls else "word" if name in identifiers else "-"
            labels = (calls.get(name, set()) | loose) & options
            output.writerow([row["scope"], name, row["status"], row["native_options"],
                             row["unverified_options"], seen, " ".join(sorted(labels)) or "-", row["evidence_or_limit"]])

    # Unscoped labels and user-selected arguments cannot establish support.
    # Keep these separate from documented call options and verified gaps.
    unknown = sorted(set(calls) - known)
    unscoped = sorted(loose - set().union(*reviewed.values(), *calls.values()))
    new_labels = {}
    for name, labels in calls.items():
        extra = labels - reviewed[name]
        if name in ("part", "assembly"):
            extra -= parameters
        if extra:
            new_labels[name] = sorted(extra)
    print(f"{len(calls)} distinct calls found, reviewed forms by scope:", ", ".join(f"{v} {k}" for k, v in sorted(counts.items())), file=sys.stderr)
    if unknown:
        print("Unreviewed calls:", " ".join(unknown), file=sys.stderr)
    for name, labels in sorted(new_labels.items()):
        print(f"Unclassified labels on {name} (possibly parameter names):", " ".join(labels), file=sys.stderr)
    if unscoped:
        print("Standalone labels without a known call:", " ".join(unscoped), file=sys.stderr)
    return 0


def invoke(command, source=""):
    try:
        proc = subprocess.run(command, text=True, input=source, capture_output=True, timeout=120, check=False)
    except subprocess.TimeoutExpired:
        return False, "timed out"
    result = (proc.stdout if proc.returncode == 0 else proc.stderr or proc.stdout).strip()
    return proc.returncode == 0, result[:1024]


def run(options, directory):
    with options.manual.open("rb") as stream:
        data = stream.read(8 * 1024 * 1024 + 1)
    if len(data) > 8 * 1024 * 1024:
        raise ValueError("reference exceeds 8 MiB")
    text = data.decode("utf-8-sig")
    cases = list(examples(text))
    if not 1 <= len(cases) <= 1024:
        raise ValueError("expected 1 to 1024 code fences")

    if options.inventory:
        return inventory(text, cases)
    assets = {}
    for entry in options.asset:
        name, _, path = entry.partition("=")
        if not name or not path or name in assets or not Path(path).is_file():
            raise ValueError(f"expected a unique --asset NAME=FILE, got {entry}")
        assets[name] = Path(path).resolve()

    modules, paths = {}, []
    for index, case in enumerate(cases, 1):
        path = directory / f"case-{index}.part"
        path.write_bytes(case.source.encode())
        paths.append(path)
        if case.complete:
            if case.name in modules or case.name in assets:
                raise ValueError(f"duplicate example name {case.name}")
            modules[case.name] = (case.source, path)

    selected = set(options.case or range(1, len(cases) + 1))
    if min(selected) < 1 or max(selected) > len(cases):
        raise ValueError(f"expected a case number in 1..{len(cases)}")
    stats = {"complete": Counter(), "fragment": Counter()}
    parsed = 0
    complete = 0
    for index, (case, path) in enumerate(zip(cases, paths), 1):
        if index not in selected:
            continue
        complete += int(case.complete)
        counts = stats["complete" if case.complete else "fragment"]
        label = case.name if case.complete else "wrapped fragment"
        prefix = f"{index:3} line {case.line:4} {label}"
        ok, detail = invoke([options.lab, "parse", path])
        if not ok:
            counts["failed"] += 1
            print(prefix, "parse FAILED", detail.replace(str(path), label))
            continue
        parsed += 1
        if not options.sc_source or not (case.complete or options.fragments):
            print(prefix, "parse OK")
            continue
        source = case.source
        if case.setup is not None:
            line, body = case.setup
            prefix += f" + setup line {line}"
            source = PREFIX + body + "\n" + source.removeprefix(PREFIX)
        mappings, missing = dependencies(source, modules, assets)
        if missing:
            counts["missing"] += 1
            print(prefix, "parse OK, missing resources", ", ".join(missing))
            continue
        package = directory / f"case-{index}.sc"
        ok, detail = invoke([options.sc_source, "pack", package, *mappings], source)
        if not ok:
            counts["failed"] += 1
            print(prefix, "parse OK, pack FAILED", detail)
            continue
        counts["packed"] += 1
        if options.reopen:
            cached = directory / f"built-{index}.sc"
            ok, detail = invoke([options.sc_source, "build", package, cached])
            if not ok:
                counts["failed"] += 1
                print(prefix, "parse + pack OK, build FAILED", detail)
                continue
            with zipfile.ZipFile(cached) as archive, zipfile.ZipFile(package) as original:
                if ("cache/bodies.bin" not in archive.namelist() or
                        "document.json" in archive.namelist() or
                        any(original.read(name) != archive.read(name) for name in original.namelist())):
                    counts["failed"] += 1
                    print(prefix, "reopen FAILED, changed inputs or missing native cache")
                    continue
            counts["reopened"] += 1
            package = cached
        ok, detail = invoke([options.sc_source, "check", package])
        counts["checked" if ok else "failed"] += 1
        print(prefix, "parse + pack OK, check", "OK" if ok else "FAILED", detail)
    print(f"Parsed {parsed}/{len(selected)} fences ({complete} complete, {len(selected) - complete} wrapped)")
    if options.sc_source:
        for kind, count in stats.items():
            if kind == "complete" or options.fragments:
                print(
                    f"{kind.title()} cases packed {count['packed']}, checked {count['checked']}, "
                    + (f"reopened {count['reopened']}, " if options.reopen else "")
                    + f"missing resources {count['missing']}, failed {count['failed']}"
                )
    if any(count["failed"] for count in stats.values()):
        return 1
    return 2 if any(count["missing"] for count in stats.values()) else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manual", type=Path)
    parser.add_argument("--lab", type=Path, default=Path(__file__).resolve().parents[1] / "target/debug/solidscript-lab")
    parser.add_argument("--sc-source", type=Path)
    parser.add_argument("--reopen", action="store_true", help="build, compare all saved inputs and check the rebuilt file")
    parser.add_argument("--inventory", action="store_true", help="review fences and inline calls against coverage.tsv and emit TSV without running CAD")
    parser.add_argument("--case", action="append", type=int, help="only exercise this 1-based fence (repeatable)")
    parser.add_argument("--fragments", action="store_true", help="also pack and check wrapped examples")
    parser.add_argument("--asset", action="append", default=[], metavar="NAME=FILE")
    options = parser.parse_args()
    if options.inventory and (options.sc_source or options.fragments or options.asset or options.case):
        parser.error("--inventory is separate from the executable conformance run")
    if (options.asset or options.fragments or options.reopen) and not options.sc_source:
        parser.error("--asset, --fragments and --reopen require --sc-source")
    try:
        with tempfile.TemporaryDirectory(prefix="partdown-reference-") as temp:
            return run(options, Path(temp))
    except (ValueError, OSError, zipfile.BadZipFile, KeyError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
