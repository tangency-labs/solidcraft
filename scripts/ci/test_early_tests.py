#!/usr/bin/env python3
"""Tests of early_tests.py with a stand-in for cargo: `python3 -I scripts/ci/test_early_tests.py`."""
import concurrent.futures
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
CARGO = (r'''#!%s%s
import json, os, sys
plan = json.load(open("plan.json")); a = sys.argv[1:]
log = lambda x: open("log", "a").write(x + "\n")
def ask(name):
    """Asks a test program for its tests, as nextest does; it hangs as often as the plan says."""
    stuck = plan.get("stuck", {})
    slow = plan.get("slow", {})
    if name not in stuck and name not in slow:
        return
    import subprocess
    hangs = open("log").read().count("asked " + name + " ") < stuck.get(name, 0)
    if name in stuck: log("asked " + name + " " + ("hangs" if hangs else "answers"))
    code = subprocess.run([sys.executable, "-IS", "-c", "import sys, time; time.sleep(float(sys.argv[-1]))", "--list", "--format", "terse", "30" if hangs else str(slow.get(name, 0))]).returncode
    if code: sys.exit(104)
def pick_cases(a):
    if "--partition" not in a:
        return "tu"
    spec = a[a.index("--partition") + 1]
    if spec == "hash:1/2":
        return "t"
    if spec == "hash:2/2":
        return "u"
    return "tu"
if a[0] == "metadata":
    print("{}")
elif a[0] == "test":
    for x in plan.get("scripts", []):
        print(json.dumps({"reason": "build-script-executed", "package_id": x, "out_dir": f"/t/ci/build/{x}-1/out", "env": plan["scripts"][x]}), flush=True)
    for package, kind, name, test, path in plan["built"]:
        print(json.dumps({"reason": "compiler-artifact", "package_id": package, "target": {"kind": [kind], "name": name}, "profile": {"test": test}, "executable": path}), flush=True)
    if plan.get("wait"):
        import time
        end = time.time() + 40
        while time.time() < end and "run early" not in (open("log").read() if os.path.exists("log") else ""):
            time.sleep(0.01)
    log("built"); sys.exit(plan.get("build", 0))
elif a[:2] == ["nextest", "list"] and "--list-type" in a:
    print(json.dumps(plan["real"]))
elif a[:2] == ["nextest", "list"]:
    ask("all")
    ids = json.load(open(a[a.index("--binaries-metadata") + 1]))["rust-binaries"]
    cases = pick_cases(a)
    if "--partition" in a:
        log("list partition " + a[a.index("--partition") + 1])
    print(json.dumps({"rust-suites": {i: {"testcases": {**{c: {"filter-match": {"status": "matches"}} for c in cases}, "skipped": {"filter-match": {"status": "mismatch"}}}} for i in ids}}))
else:
    data = json.load(open(a[a.index("--binaries-metadata") + 1])); config = a[a.index("--config-file") + 1]
    name = os.path.basename(config)[:-5]; stamps = data["rust-build-meta"].get("build-script-info")
    if plan.get("paths"): log("paths " + name + " " + " ".join(sorted(b["binary-path"] for b in data["rust-binaries"].values())))
    if stamps: log("stamps " + name + " " + json.dumps(stamps))
    if "--partition" in a:
        log("run partition " + name + " " + a[a.index("--partition") + 1])
    log("run " + name + " " + " ".join(sorted(data["rust-binaries"])))
    ask(name)
    if name == "early" and plan.get("hang"):
        import time
        time.sleep(60)
    out = os.path.join(config[:-5], a[a.index("--profile") + 1]); os.makedirs(out)
    cases = pick_cases(a)
    open(os.path.join(out, "junit.xml"), "w").write('<testsuites tests="2" failures="1">' + "".join('<testsuite name="%%s">%%s</testsuite>' %% (i, "".join('<testcase name="%%s"/>' %% t for t in cases if [i, t] not in plan.get("lost", []))) for i in data["rust-binaries"]) + "</testsuites>"); sys.exit(plan.get(name, 0))
''' % (sys.executable, " -IS" if os.name != "nt" else ""))


def listing(*names, meta="a"):
    return {"rust-build-meta": {"target-directory": "/t", "note": meta, "non-test-binaries": {"p": [{"name": "cli", "kind": "bin-exe", "path": "ci/cli"}]}},
            "rust-binaries": {n: {"binary-id": n, "package-id": f"{n} 1", "kind": "lib", "binary-name": n, "binary-path": f"/t/{n}-1"} for n in names}}


def read(path):
    """The file's text, or nothing when there is no such file."""
    try:
        with open(path, encoding="utf-8") as f:
            return f.read()
    except FileNotFoundError:
        return ""


ALL = ("solidcraft-doc", "solidcraft-cli::integration", "solidcraft-engine", "solidcraft-ui-egui")
BUILT = [("cli 1", "bin", "cli", False, "/t/ci/cli"), *((f"{n} 1", "rlib", n, True, f"/t/{n}-1") for n in ALL)]


class EarlyTests(unittest.TestCase):
    def _run_go(self, saved=None, what=("run", "--profile", "ci-merge", "--filter", "all()", "--junit", "out/junit.xml"), **plan):
        """Thread-safe runner; returns (exit code, log lines, report names, report, stdout, saved)."""
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(f"{d}/bin"), os.makedirs(f"{d}/.config"), os.makedirs(f"{d}/target")
            with open(f"{d}/bin/cargo", "w", encoding="utf-8") as f:
                f.write(CARGO)
            os.chmod(f"{d}/bin/cargo", stat.S_IRWXU)
            if "slow" in plan or "stuck" in plan:  # stub gdb/sudo so hang tests never invoke system apt-get/gdb
                gdb_cmd = "sleep 2.2" if "slow" in plan else "true"
                for name, text in (("gdb", gdb_cmd), ("sudo", 'shift; exec "$@"')):
                    with open(f"{d}/bin/{name}", "w", encoding="utf-8") as f:
                        f.write(f"#!/bin/sh\n{text}\n")
                    os.chmod(f"{d}/bin/{name}", stat.S_IRWXU)
            open(f"{d}/.config/nextest.toml", "w", encoding="utf-8").close()
            with open(f"{d}/plan.json", "w", encoding="utf-8") as f:
                json.dump({"built": BUILT, "real": listing(*ALL), **plan}, f)
            if saved is not None:
                with open(f"{d}/target/.test-binaries.json", "w", encoding="utf-8") as f:
                    f.write(saved if isinstance(saved, str) else json.dumps(saved))
            r = subprocess.run([sys.executable, "-IS", SCRIPT, *what], cwd=d, env={**os.environ, "PATH": f"{d}/bin:{os.environ['PATH']}"},
                               capture_output=True, text=True, timeout=90)
            log = read(f"{d}/log").splitlines()
            text = read(f"{d}/out/junit.xml")
            report = ET.fromstring(text) if text else None
            reports = sorted(x.get("name") for x in report) if text else []
            return r.returncode, log, reports, report, r.stdout, read(f"{d}/target/.test-binaries.json")

    def go(self, saved=None, what=("run", "--profile", "ci-merge", "--filter", "all()", "--junit", "out/junit.xml"), **plan):
        """Runs the script; returns (exit code, the log's lines, the parts in the report)."""
        code, log, reports, self.report, self.out, self.saved = self._run_go(saved, what, **plan)
        return code, log, reports

    def go_many(self, calls, *, sleep_bound=False):
        """Runs independent `(saved, what, plan)` cases in parallel."""
        cap = int(os.environ.get("SOLIDCRAFT_TEST_WORKERS", os.cpu_count() or 1))
        if sleep_bound:
            workers = max(1, len(calls))
        elif _IN_PARALLEL_MAIN and len(calls) > 1:
            workers = max(2, min(len(calls), max(2, cap // 2)))
        else:
            workers = max(1, min(len(calls), cap))
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            return list(pool.map(lambda c: self._run_go(c[0], c[1], **c[2]), calls))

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
        for scripts in ({"cli 1": None}, {"cli 1": {}}, {"cli 1": {"envs": None}}, ["cli 1"], "cli 1"):
            odd.append(listing(*ALL))
            odd[-1]["rust-build-meta"]["build-script-info"] = scripts
        odd.append(listing(*ALL))
        odd[-1]["rust-build-meta"]["build-script-out-dirs"] = ["cli 1"]
        cases = (None, "", "{", "[]", "{}", listing(), *odd)
        default_what = ("run", "--profile", "ci-merge", "--filter", "all()", "--junit", "out/junit.xml")
        for saved, res in zip(cases, self.go_many([(s, default_what, {}) for s in cases])):
            self.assertEqual(res[:3], (0, ["built", self.WHOLE], sorted(ALL)), saved)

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
        default_what = ("run", "--profile", "ci-merge", "--filter", "all()", "--junit", "out/junit.xml")
        specs = [(p, t, e) for p in ("solidcraft-doc", "solidcraft-engine") for t in ("tu", "u") for e in ({}, {"early": 100})]
        results = self.go_many([(listing(*ALL), default_what, {"wait": True, "lost": [[p, t] for t in tests], **ends}) for p, tests, ends in specs])
        for (program, tests, ends), res in zip(specs, results):
            code, out = res[0], res[4]
            want = f"::error title=Tests did not run::{len(tests)} selected tests are not in the report" + "".join(f"\n  {program} {t}" for t in tests) + "\n"
            self.assertEqual((code, want in out), (1, True), (program, tests, ends))

    def test_a_build_made_another_way_throws_the_early_results_away(self):
        default_what = ("run", "--profile", "ci-merge", "--filter", "all()", "--junit", "out/junit.xml")
        reals = (listing(*ALL, meta="b"), self.moved())
        for code, log, reports, _, _, _ in self.go_many([(listing(*ALL), default_what, {"wait": True, "hang": True, "real": real}) for real in reals]):
            self.assertEqual((code, log[-1], reports), (0, self.WHOLE, sorted(ALL)))

    def stamped(self, commit):
        data = listing(*ALL)
        data["rust-build-meta"]["build-script-info"] = {"cli 1": {"envs": {"COMMIT": commit}}, "sys 1": {"envs": {}}}
        return data

    def test_the_early_part_has_this_builds_commit_and_not_the_lists(self):
        code, log, reports = self.go(self.stamped("old"), wait=True, real=self.stamped("new"), scripts={"sys 1": [], "other 1": [["A", "b"]], "cli 1": [["COMMIT", "new"]]})
        stamps = json.dumps(self.stamped("new")["rust-build-meta"]["build-script-info"])
        self.assertEqual((code, log, reports), (0, [f"stamps early {stamps}", self.EARLY, "built", f"stamps late {stamps}", self.LATE], sorted(ALL)))

    def test_the_early_part_has_this_builds_script_folders(self):
        old, new = listing(*ALL), listing(*ALL)
        old["rust-build-meta"]["build-script-out-dirs"] = {"cli 1": "ci/build/cli 1-0/out"}
        new["rust-build-meta"]["build-script-out-dirs"] = {"cli 1": "ci/build/cli 1-1/out"}
        self.assertEqual(self.go(old, wait=True, real=new, scripts={"cli 1": []}), (0, [self.EARLY, "built", self.LATE], sorted(ALL)))

    def test_nothing_starts_before_the_build_scripts_have_run(self):
        code, log, reports = self.go(self.stamped("old"), real=self.stamped("new"))
        self.assertEqual((code, log[0], log[-1], reports), (0, "built", self.WHOLE, sorted(ALL)))
        self.assertIn("nothing started early: cli 1", self.out)

    def moved(self):
        data = listing(*ALL)
        data["rust-binaries"]["solidcraft-doc"]["binary-path"] = "/t/solidcraft-doc-2"
        return data

    def test_a_binary_with_a_new_hash_runs_early_from_its_new_path(self):
        new = [(*b[:4], "/t/solidcraft-doc-2") if b[2] == "solidcraft-doc" else b for b in BUILT]
        code, log, reports = self.go(listing(*ALL), wait=True, built=new, real=self.moved(), paths=True)
        self.assertEqual((code, log[:3], log[-1], reports), (
            0, ["paths early /t/solidcraft-cli::integration-1 /t/solidcraft-doc-2", self.EARLY, "built"], self.LATE, sorted(ALL)))

    def test_a_library_and_a_program_of_one_name_are_told_apart(self):
        # One package with both, as solidcraft-cli could have; each is built to a new path.
        def data(*paths):
            whole = listing(*ALL, "both", "both::bin/both")
            for name, kind, path in zip(("both", "both::bin/both"), ("lib", "bin"), paths):
                whole["rust-binaries"][name].update({"package-id": "both 1", "kind": kind, "binary-name": "both", "binary-path": path})
            return whole
        # The program itself, which is no test, comes last: it must not count as the program's tests.
        new = [*BUILT, ("both 1", "bin", "both", True, "/t/bin-2"), ("both 1", "rlib", "both", True, "/t/lib-2"), ("both 1", "bin", "both", False, "/t/ci/both")]
        code, log, reports = self.go(data("/t/lib-1", "/t/bin-1"), wait=True, built=new, real=data("/t/lib-2", "/t/bin-2"), paths=True)
        self.assertEqual((code, log[0], log[-1], reports), (
            0, "paths early /t/bin-2 /t/lib-2 /t/solidcraft-cli::integration-1 /t/solidcraft-doc-1", self.LATE, sorted([*ALL, "both", "both::bin/both"])))
        default_what = ("run", "--profile", "ci-merge", "--filter", "all()", "--junit", "out/junit.xml")
        calls = [
            (data("/t/lib-1", "/t/bin-1"), default_what, {"built": [b for b in order if b[4] != lost], "real": data("/t/lib-2", "/t/bin-2")})
            for order in (new, [new[-1], *new[:-1]])
            for lost in ("/t/bin-2", "/t/lib-2")
        ]
        for (_, _, _), (code, log, _, _, out, _) in zip(calls, self.go_many(calls)):
            self.assertEqual((code, log[0], "nothing started early: both 1 " in out), (0, "built", True))

    def test_two_binaries_of_one_name_start_nothing_early(self):
        twins = listing(*ALL)
        twins["rust-binaries"]["solidcraft-cli::integration"].update({"package-id": "solidcraft-doc 1", "binary-name": "solidcraft-doc"})
        self.assertEqual(self.go(twins, real=twins), (0, ["built", self.WHOLE], sorted(ALL)))
        self.assertIn("no list from an earlier build", self.out)

    def test_the_log_names_what_differs(self):
        default_what = ("run", "--profile", "ci-merge", "--filter", "all()", "--junit", "out/junit.xml")
        calls = [
            (listing(*ALL), default_what, {"wait": True, "hang": True, "real": listing(*ALL, meta="b")}),
            (self.stamped("a"), default_what, {"wait": True, "hang": True, "real": listing(*ALL), "scripts": {"sys 1": [], "cli 1": [["COMMIT", "a"]]}}),
            (listing(*ALL), default_what, {"wait": True, "hang": True, "real": self.stamped("a")}),
        ]
        wants = (
            "differs from the list at /rust-build-meta/note:",
            "differs from the list at /rust-build-meta/build-script-info:",
            "differs from the list at /rust-build-meta/build-script-info:",
        )
        for want, res in zip(wants, self.go_many(calls)):
            self.assertIn(want, res[4])

    def test_a_failed_build_fails_and_runs_nothing_more(self):
        code, log, _ = self.go(listing(*ALL), wait=True, hang=True, build=101)
        self.assertEqual((code, log), (101, [self.EARLY, "built"]))

    def test_a_failure_in_either_part_is_the_result(self):
        default_what = ("run", "--profile", "ci-merge", "--filter", "all()", "--junit", "out/junit.xml")
        cases = (({"early": 100}, 100), ({"late": 100}, 100), ({"early": 100, "late": 4}, 4), ({"early": 96, "late": 100}, 96))
        results = self.go_many([(listing(*ALL), default_what, {"wait": True, **ends}) for ends, _ in cases])
        for (ends, want), res in zip(cases, results):
            self.assertEqual(res[0], want, ends)

    HANGS = ("run", "--profile", "ci-merge", "--filter", "all()", "--junit", "out/junit.xml", "--list-limit", "0.4")

    @unittest.skipUnless(os.path.isdir("/proc"), "reads /proc")
    def test_a_program_that_hangs_when_asked_for_its_tests_is_shown_and_asked_once_more(self):
        names = ("early", "late", "all")
        results = self.go_many([(listing(*ALL), self.HANGS, {"wait": True, "stuck": {name: 1}}) for name in names], sleep_bound=True)
        for name, (code, log, reports, _, out, _) in zip(names, results):
            self.assertEqual((code, reports, [x for x in log if x.startswith("asked")]), (0, sorted(ALL), [f"asked {name} hangs", f"asked {name} answers"]), out)
            self.assertEqual((out.count("did not list its tests in 0.4 seconds"), out.count("::group::Threads of process")), (1, 1), name)

    @unittest.skipUnless(os.path.isdir("/proc"), "reads /proc")
    def test_a_program_that_hangs_twice_fails_the_job(self):
        names = ("early", "late", "all")
        results = self.go_many([(listing(*ALL), self.HANGS, {"wait": True, "stuck": {name: 9}}) for name in names], sleep_bound=True)
        for name, (code, log, _, _, out, _) in zip(names, results):
            self.assertEqual((code, [x for x in log if x.startswith("asked")]), (104, [f"asked {name} hangs"] * 2), out)

    @unittest.skipUnless(os.path.isdir("/proc"), "reads /proc")
    def test_a_program_that_answers_while_it_is_shown_keeps_its_first_result(self):
        names = ("early", "late")
        results = self.go_many([(listing(*ALL), self.HANGS, {"wait": True, "slow": {name: 1.5}, name: 100}) for name in names], sleep_bound=True)
        for name, (code, log, reports, _, out, _) in zip(names, results):
            self.assertEqual((code, reports, [x.split()[1] for x in log if x.startswith("run ")]), (100, sorted(ALL), ["early", "late"]), out)
            self.assertEqual((out.count("did not list its tests in 0.4 seconds"), out.count("starting it once more")), (1, 0), name)

    def test_save_keeps_the_real_list(self):
        self.assertEqual(self.go(what=("save",))[0], 0)
        self.assertEqual(json.loads(self.saved), listing(*ALL))

    def test_partition_is_forwarded_to_run_and_list_verification(self):
        shards = ("hash:1/2", "hash:2/2")
        calls = [
            (listing(*ALL), ("run", "--profile", "ci-merge", "--filter", "all()", "--partition", p, "--junit", "out/junit.xml"), {"wait": True})
            for p in shards
        ]
        results = self.go_many(calls)
        seen = set()
        for part, (code, log, _, report, out, _) in zip(shards, results):
            self.assertEqual(code, 0, out)
            self.assertIn(f"run partition early {part}", log)
            self.assertIn(f"run partition late {part}", log)
            self.assertIn(f"list partition {part}", log)
            for suite in report:
                for tc in suite:
                    key = (suite.get("name"), tc.get("name"))
                    self.assertNotIn(key, seen, f"duplicate test across shards: {key}")
                    seen.add(key)
        expected = {(s, c) for s in ALL for c in "tu"}
        self.assertEqual(seen, expected)


_IN_PARALLEL_MAIN = False


def _run_parallel_main() -> int:
    global _IN_PARALLEL_MAIN
    loader = unittest.defaultTestLoader
    names = list(loader.getTestCaseNames(EarlyTests))
    # Timing-sensitive `/proc` hang/slow tests already parallelize their subcases internally via
    # `go_many`; run them sequentially after the non-timing tests so subprocess startup jitter
    # under oversubscribed CPUs cannot race the 0.15s `--list-limit`.
    timing = [n for n in names if "hangs" in n or "answers_while_it_is_shown" in n]
    heavy = {
        "test_without_a_usable_list_everything_runs_after_the_build": 0,
        "test_a_test_that_did_not_run_fails_the_job_by_name": 1,
        "test_a_library_and_a_program_of_one_name_are_told_apart": 2,
        "test_a_failure_in_either_part_is_the_result": 3,
        "test_the_log_names_what_differs": 4,
    }
    parallel = sorted((n for n in names if n not in timing), key=lambda n: (heavy.get(n, 99), n))
    cap = int(os.environ.get("SOLIDCRAFT_TEST_WORKERS", os.cpu_count() or 1))
    workers = max(1, min(len(parallel), cap))

    def _run_one(name: str) -> tuple[str, unittest.TestResult]:
        res = unittest.TestResult()
        EarlyTests(name).run(res)
        return name, res

    failed = 0
    results: list[tuple[str, unittest.TestResult]] = []
    _IN_PARALLEL_MAIN = True
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            results.extend(pool.map(_run_one, parallel))
    finally:
        _IN_PARALLEL_MAIN = False
    # The three timing tests are sleep-bound (near-zero CPU) once `parallel` finishes, so running
    # them side by side overlaps their sleeps without risking CPU starvation.
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, len(timing))) as pool:
        results.extend(pool.map(_run_one, timing))
    for _name, res in results:
        for case, tb in (*res.failures, *res.errors):
            failed += 1
            sys.stderr.write(f"FAIL: {case}\n{tb}\n")
    if failed:
        sys.stderr.write(f"FAILED ({failed} failure(s) in {len(names)} tests)\n")
        return 1
    sys.stderr.write(f"Ran {len(names)} tests (parallel={len(parallel)}, timing={len(timing)}, workers={workers})\n\nOK\n")
    return 0


if __name__ == "__main__":
    if len(sys.argv) == 1:
        raise SystemExit(_run_parallel_main())
    unittest.main()
