#!/usr/bin/env python3
"""Tests of early_tests.py with a stand-in for cargo: `python3 -I scripts/ci/test_early_tests.py`."""
import json
import os
import stat
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "early_tests.py")
# `cargo` for the tests: plan.json says what the build makes, what nextest lists and how the parts end.
CARGO = r'''#!%s
import json, os, sys, time
plan = json.load(open("plan.json")); a = sys.argv[1:]
log = lambda x: open("log", "a").write(x + "\n")
if a[0] == "metadata":
    print("{}")
elif a[0] == "test":
    for x in plan["built"]:
        print(json.dumps({"reason": "compiler-artifact", "executable": x}), flush=True)
    end = time.time() + 40
    while plan.get("wait") and time.time() < end and "run early" not in (open("log").read() if os.path.exists("log") else ""):
        time.sleep(0.02)
    log("built"); sys.exit(plan.get("build", 0))
elif a[:2] == ["nextest", "list"] and "--list-type" in a:
    print(json.dumps(plan["real"]))
elif a[:2] == ["nextest", "list"]:
    ids = json.load(open(a[a.index("--binaries-metadata") + 1]))["rust-binaries"]
    print(json.dumps({"rust-suites": {i: {"testcases": {"t": {"filter-match": {"status": "matches"}}, "u": {"filter-match": {"status": "matches"}}, "skipped": {"filter-match": {"status": "mismatch"}}}} for i in ids}}))
else:
    data = json.load(open(a[a.index("--binaries-metadata") + 1])); config = a[a.index("--config-file") + 1]
    name = os.path.basename(config)[:-5]; log("run " + name + " " + " ".join(sorted(data["rust-binaries"])))
    if name == "early" and plan.get("hang"): time.sleep(60)
    out = os.path.join(config[:-5], a[a.index("--profile") + 1]); os.makedirs(out)
    open(os.path.join(out, "junit.xml"), "w").write('<testsuites tests="2" failures="1">' + "".join('<testsuite name="%%s">%%s</testsuite>' %% (i, "".join('<testcase name="%%s"/>' %% t for t in "tu" if [i, t] not in plan.get("lost", []))) for i in data["rust-binaries"]) + "</testsuites>"); sys.exit(plan.get(name, 0))
''' % sys.executable


def listing(*names, meta="a"):
    return {"rust-build-meta": {"target-directory": "/t", "note": meta, "non-test-binaries": {"p": [{"name": "cli", "kind": "bin-exe", "path": "ci/cli"}]}},
            "rust-binaries": {n: {"binary-id": n, "binary-path": f"/t/{n}-1"} for n in names}}


def read(path):
    """The file's text, or nothing when there is no such file."""
    try:
        with open(path, encoding="utf-8") as f:
            return f.read()
    except FileNotFoundError:
        return ""


ALL = ("solidcraft-doc", "solidcraft-cli::integration", "solidcraft-engine", "solidcraft-ui-egui")
BUILT = ["/t/ci/cli", *(f"/t/{n}-1" for n in ALL)]


class EarlyTests(unittest.TestCase):
    def go(self, saved=None, what=("run", "--profile", "ci-merge", "--filter", "all()", "--junit", "out/junit.xml"), **plan):
        """Runs the script; returns (exit code, the log's lines, the parts in the report)."""
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(f"{d}/bin"), os.makedirs(f"{d}/.config"), os.makedirs(f"{d}/target")
            with open(f"{d}/bin/cargo", "w", encoding="utf-8") as f:
                f.write(CARGO)
            os.chmod(f"{d}/bin/cargo", stat.S_IRWXU)
            open(f"{d}/.config/nextest.toml", "w", encoding="utf-8").close()
            with open(f"{d}/plan.json", "w", encoding="utf-8") as f:
                json.dump({"built": BUILT, "real": listing(*ALL), **plan}, f)
            if saved is not None:
                with open(f"{d}/target/.test-binaries.json", "w", encoding="utf-8") as f:
                    f.write(saved if isinstance(saved, str) else json.dumps(saved))
            r = subprocess.run([sys.executable, "-I", SCRIPT, *what], cwd=d, env={**os.environ, "PATH": f"{d}/bin:{os.environ['PATH']}"},
                               capture_output=True, text=True, timeout=90)
            log = read(f"{d}/log").splitlines()
            text = read(f"{d}/out/junit.xml")
            self.report = ET.fromstring(text) if text else None
            reports = sorted(x.get("name") for x in self.report) if text else []
            self.out = r.stdout
            self.saved = read(f"{d}/target/.test-binaries.json")
            return r.returncode, log, reports

    EARLY = "run early solidcraft-cli::integration solidcraft-doc"
    LATE = "run late solidcraft-engine solidcraft-ui-egui"
    WHOLE = "run late " + " ".join(sorted(ALL))

    def test_the_finished_binaries_run_before_the_build_ends_and_the_rest_after(self):
        self.assertEqual(self.go(listing(*ALL), wait=True), (0, [self.EARLY, "built", self.LATE], sorted(ALL)))
        self.assertEqual((self.report.get("tests"), self.report.get("failures")), ("4", "2"))

    def test_without_a_usable_list_everything_runs_after_the_build(self):
        odd = []
        for programs in ([], {"p": [{"kind": "bin-exe"}]}, {"p": ["cli"]}, {"p": None}):
            odd.append(listing(*ALL))
            odd[-1]["rust-build-meta"]["non-test-binaries"] = programs
        for saved in (None, "", "{", "[]", "{}", listing(), *odd):
            self.assertEqual(self.go(saved), (0, ["built", self.WHOLE], sorted(ALL)), saved)

    def test_a_binary_that_is_no_longer_built_starts_nothing_early(self):
        self.assertEqual(self.go(listing(*ALL, "solidcraft-gone")), (0, ["built", self.WHOLE], sorted(ALL)))

    def test_a_new_binary_runs_with_the_late_part(self):
        code, log, reports = self.go(listing(*ALL), wait=True, real=listing(*ALL, "solidcraft-new"))
        self.assertEqual((code, log[2], reports), (0, "run late solidcraft-engine solidcraft-new solidcraft-ui-egui", sorted([*ALL, "solidcraft-new"])))

    def test_a_binary_missing_from_the_saved_list_still_runs(self):
        code, log, reports = self.go(listing(*(n for n in ALL if n != "solidcraft-doc")), wait=True)
        self.assertEqual((code, log[2], reports), (0, "run late solidcraft-doc solidcraft-engine solidcraft-ui-egui", sorted(ALL)))

    def test_a_test_that_did_not_run_fails_the_job_by_name(self):
        # A whole program, and one of a program's two tests; in the early part and in the late one.
        for program in ("solidcraft-doc", "solidcraft-engine"):
            for tests in ("tu", "u"):
                for ends in ({}, {"early": 100}):
                    code, _, _ = self.go(listing(*ALL), wait=True, lost=[[program, t] for t in tests], **ends)
                    want = f"::error title=Tests did not run::{len(tests)} selected tests are not in the report" + "".join(f"\n  {program} {t}" for t in tests) + "\n"
                    self.assertEqual((code, want in self.out), (1, True), (program, tests, ends))

    def test_a_build_made_another_way_throws_the_early_results_away(self):
        moved = listing(*ALL)
        moved["rust-binaries"]["solidcraft-doc"]["binary-path"] = "/t/solidcraft-doc-2"
        for real in (listing(*ALL, meta="b"), moved):
            code, log, reports = self.go(listing(*ALL), wait=True, hang=True, real=real)
            self.assertEqual((code, log[-1], reports), (0, self.WHOLE, sorted(ALL)))

    def test_a_failed_build_fails_and_runs_nothing_more(self):
        code, log, _ = self.go(listing(*ALL), wait=True, hang=True, build=101)
        self.assertEqual((code, log), (101, [self.EARLY, "built"]))

    def test_a_failure_in_either_part_is_the_result(self):
        for ends, want in (({"early": 100}, 100), ({"late": 100}, 100), ({"early": 100, "late": 4}, 4), ({"early": 96, "late": 100}, 96)):
            self.assertEqual(self.go(listing(*ALL), wait=True, **ends)[0], want, ends)

    def test_save_keeps_the_real_list(self):
        self.assertEqual(self.go(what=("save",))[0], 0)
        self.assertEqual(json.loads(self.saved), listing(*ALL))


if __name__ == "__main__":
    unittest.main()
