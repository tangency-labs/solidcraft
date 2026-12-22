#!/usr/bin/env python3
"""Build the workspace's tests and run them, starting before the last two crates have compiled.

    python3 -I scripts/ci/early_tests.py run --profile PROFILE --filter EXPR --junit PATH
    python3 -I scripts/ci/early_tests.py save

The unit tests of solidcraft-engine and solidcraft-ui-egui (LATE) compile alone for the last
minutes of the build, on a third of the machine. `run` starts the tests of every other binary as
soon as those are built, and the LATE ones when the build is done.

nextest needs a list of the test binaries, which it can make only once everything is built. So the
early part starts from the list of an earlier build (LIST, which `save` writes on main's target/
disk), and nothing in it is trusted:
  - a binary runs only after this build reported it as built or up to date;
  - when the build is done, nextest makes the real list. Unless the early part's entries and the
    build's own data are the same there, the early results are thrown away and every test runs;
  - every binary of the real list that the early part did not run, runs then;
  - at the end nextest lists every test the filter selects in the finished build. One that is not
    in the report fails the job, by name.
Without a list, or when one of its binaries is no longer built, everything runs after the build.

The report of both parts together goes to PATH, as one nextest run writes it. Exits with 0 when
every test passed, 100 when a test failed (nextest's own code), and anything else for
an error: a failed build, or nextest's own.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import xml.etree.ElementTree as ET

LATE = ("solidcraft-engine", "solidcraft-ui-egui")
LIST = "target/.test-binaries.json"
PARTS = "target/nextest/parts"
KINDS = ["--workspace", "--lib", "--bins", "--tests"]
TESTS_FAILED = 100


def say(text):
    print(f"early-tests: {text}", flush=True)


def real_list():
    """The list nextest makes of the binaries of a finished build."""
    out = subprocess.run(
        ["cargo", "nextest", "list", *KINDS, "--cargo-profile", "ci", "--locked", "--list-type", "binaries-only", "--message-format", "json"],
        stdout=subprocess.PIPE, check=True).stdout
    return json.loads(out)


def saved_list(path=LIST):
    """The list an earlier build left, or None when there is none that can be used."""
    try:
        with open(path, encoding="utf-8") as f:
            data = json.load(f)
        data["rust-build-meta"]["target-directory"], data["rust-build-meta"]["non-test-binaries"]
        paths = [b["binary-path"] for b in data["rust-binaries"].values()]
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return None
    return data if paths else None


def part(data, keep):
    """`data` with only the test binaries whose id `keep` accepts."""
    return {**data, "rust-binaries": {k: v for k, v in data["rust-binaries"].items() if keep(k)}}


def needed(data):
    """Every executable the tests of `data` run: the test binaries and the programs they start."""
    meta = data["rust-build-meta"]
    programs = {os.path.join(meta["target-directory"], b["path"]) for bs in meta["non-test-binaries"].values() for b in bs if b["kind"] == "bin-exe"}
    return programs | {b["binary-path"] for b in data["rust-binaries"].values()}


def same(early, real):
    """Whether the real list has every entry of `early` as it was run, built the same way."""
    return early["rust-build-meta"] == real["rust-build-meta"] and all(
        real["rust-binaries"].get(k) == v for k, v in early["rust-binaries"].items())


def nextest(what, name, data, args):
    """The command `cargo nextest WHAT` on the binaries of `data`, with a report of its own."""
    base = os.path.join(PARTS, name)
    with open(f"{base}.json", "w", encoding="utf-8") as f:
        json.dump(data, f)
    with open(".config/nextest.toml", encoding="utf-8") as f:
        config = f.read()
    with open(f"{base}.toml", "w", encoding="utf-8") as f:
        f.write(f'{config}\n[store]\ndir = "{base}"\n')
    return ["cargo", "nextest", what, "--binaries-metadata", f"{base}.json", "--cargo-metadata", os.path.join(PARTS, "metadata.json"),
           "--config-file", f"{base}.toml", "--profile", args.profile, "--ignore-default-filter", "-E", args.filter]


def start(name, data, args, threads=None):
    cmd = [*nextest("run", name, data, args), "--no-tests=pass"]
    if threads:
        cmd += ["--test-threads", str(threads)]
    say(f"running the tests of {len(data['rust-binaries'])} binaries ({name})")
    return subprocess.Popen(cmd)


def merge(names, args):
    """The parts' reports as one, at the place the caller asked for. No binary is in two parts."""
    whole = ET.Element("testsuites", name="nextest-run")
    totals = dict.fromkeys(("tests", "failures", "errors"), 0)
    for name in names:
        root = ET.parse(os.path.join(PARTS, name, args.profile, "junit.xml")).getroot()
        for key in totals:
            totals[key] += int(root.get(key, "0"))
        whole.extend(root)
    whole.attrib.update({k: str(v) for k, v in totals.items()})
    os.makedirs(os.path.dirname(args.junit) or ".", exist_ok=True)
    ET.ElementTree(whole).write(args.junit, encoding="utf-8", xml_declaration=True)


def not_run(real, args):
    """The tests the filter selects in the finished build that the report does not have."""
    out = subprocess.run([*nextest("list", "all", real, args), "--message-format", "json"], stdout=subprocess.PIPE, check=True).stdout
    want = {(suite, test) for suite, s in json.loads(out)["rust-suites"].items() for test, t in s["testcases"].items()
            if t["filter-match"]["status"] == "matches"}
    have = {(s.get("name"), t.get("name")) for s in ET.parse(args.junit).getroot() for t in s.iter("testcase")}
    say(f"{len(want)} tests selected in the finished build, {len(have)} in the report")
    return sorted(want - have)


def stop(process):
    if process and process.poll() is None:
        process.terminate()
        process.wait()


def run(args):
    shutil.rmtree(PARTS, ignore_errors=True)
    os.makedirs(PARTS)
    with open(os.path.join(PARTS, "metadata.json"), "wb") as f:
        subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked"], stdout=f, check=True)
    saved = saved_list()
    early = part(saved, lambda k: k not in LATE) if saved else None
    waiting = needed(early) if early and early["rust-binaries"] else None
    if waiting is None:
        say("no list from an earlier build: every test runs after the build")
    build = subprocess.Popen(["cargo", "test", *KINDS, "--profile", "ci", "--locked", "--no-run", "--message-format", "json-render-diagnostics"],
                             stdout=subprocess.PIPE, text=True)
    first = None
    try:
        for line in build.stdout:
            if first or waiting is None or not line.startswith("{"):
                continue
            message = json.loads(line)
            if message.get("reason") == "compiler-artifact" and message.get("executable"):
                waiting.discard(message["executable"])
                if not waiting:
                    first = start("early", early, args, max(1, (os.cpu_count() or 1) * 7 // 10))
        code = build.wait()
        if code != 0:
            say("the build failed")
            return code if code not in (0, TESTS_FAILED) else 1
        real = real_list()
        if first and not same(early, real):
            say("the build differs from the list: the early results are thrown away and every test runs")
            stop(first)
            first = None
        elif waiting and not first:
            say(f"not built any more, so nothing started early: {', '.join(sorted(waiting)[:5])}")
        ran = set(early["rust-binaries"]) if first else set()
        codes = {}
        late = part(real, lambda k: k not in ran)
        if late["rust-binaries"]:
            codes["late"] = start("late", late, args).wait()
        if first:
            codes["early"] = first.wait()
    finally:
        stop(first)
        stop(build)
    bad = [c for c in codes.values() if c not in (0, TESTS_FAILED)]
    if bad:
        return bad[0] if bad[0] > 0 else 1
    merge(codes, args)
    missing = not_run(real, args)
    if missing:
        names = "".join(f"\n  {suite} {test}" for suite, test in missing[:20])
        print(f"::error title=Tests did not run::{len(missing)} selected tests are not in the report{names}", flush=True)
        return 1
    return TESTS_FAILED if TESTS_FAILED in codes.values() else 0


def save():
    data = real_list()
    with open(f"{LIST}.new", "w", encoding="utf-8") as f:
        json.dump(data, f)
    os.replace(f"{LIST}.new", LIST)
    say(f"saved the list of {len(data['rust-binaries'])} test binaries")
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    sub = ap.add_subparsers(dest="what", required=True)
    sub.add_parser("save")
    r = sub.add_parser("run")
    r.add_argument("--profile", required=True)
    r.add_argument("--filter", required=True)
    r.add_argument("--junit", required=True)
    args = ap.parse_args()
    return save() if args.what == "save" else run(args)


if __name__ == "__main__":
    sys.exit(main())
