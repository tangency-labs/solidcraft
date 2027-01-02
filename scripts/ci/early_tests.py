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
  - a binary runs only after this build reported it as built or up to date, and from the path
    reported (the hash in its name changes with a manifest);
  - what the build scripts hand to their crates (the commit, among others) and the folders they
    write to are this build's, not the list's: nextest sets them for the tests;
  - when the build is done, nextest makes the real list. Unless the early part's entries and the
    build's own data are the same there, the early results are thrown away and every test runs;
  - every binary of the real list that the early part did not run, runs then;
  - at the end nextest lists every test the filter selects in the finished build. One that is not
    in the report fails the job, by name.
Without a list, or when one of its binaries is no longer built, everything runs after the build.

nextest asks every test program for its tests before it runs one. A program that has not answered
after --list-limit seconds hangs: what its threads are doing goes to the log, and that nextest is
started once more. If a program hangs again, the job fails.

The report of both parts together goes to PATH, as one nextest run writes it. Exits with 0 when
every test passed, 100 when a test failed (nextest's own code), and anything else for
an error: a failed build, or nextest's own.
"""
import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import threading
import time
import xml.etree.ElementTree as ET

LATE = ("solidcraft-engine", "solidcraft-ui-egui")
LIST = "target/.test-binaries.json"
PARTS = "target/nextest/parts"
KINDS = ["--workspace", "--lib", "--bins", "--tests"]
TESTS_FAILED = 100
# nextest's code when a test program did not give its list. No test has run then.
LIST_FAILED = 104
# How nextest asks a test program for its tests.
ASK = ["--list", "--format", "terse"]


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
        needed(data)  # with the next lines, reads every field the early part uses
        if len({named(b) for b in data["rust-binaries"].values()}) < len(data["rust-binaries"]):
            return None  # one message of cargo would count for two binaries
        for info in scripts(data).values():
            info["envs"].items()
        script_dirs(data).items()
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return None
    return data if data["rust-binaries"] else None


def part(data, keep):
    """`data` with only the test binaries whose id `keep` accepts."""
    return {**data, "rust-binaries": {k: v for k, v in data["rust-binaries"].items() if keep(k)}}


def named(binary):
    """A test binary of a list by what it is; its file name also has a hash."""
    return f"{binary['package-id']} {binary['kind']} {binary['binary-name']}"


def needed(data):
    """Every executable the tests of `data` run: the test binaries, by what they are, and the
    programs they start, by path."""
    meta = data["rust-build-meta"]
    programs = {os.path.join(meta["target-directory"], b["path"]) for bs in meta["non-test-binaries"].values() for b in bs if b["kind"] == "bin-exe"}
    return programs | {named(b) for b in data["rust-binaries"].values()}


def built(message):
    """The test binary a message of cargo is about, as `named` has it."""
    target = message["target"]
    kind = target["kind"][0]
    return f"{message['package_id']} {'lib' if kind.endswith('lib') else kind} {target['name']}"


def scripts(data):
    """What each package's build script handed to its crate, by package: {"envs": {name: value}}."""
    return data["rust-build-meta"].get("build-script-info") or {}


def script_dirs(data):
    """The folder each package's build script writes to, by package, from the target directory."""
    return data["rust-build-meta"].get("build-script-out-dirs") or {}


def take_script(data, message):
    """Puts what cargo says of a build script into `data`, where that has the script."""
    package = message["package_id"]
    if package in scripts(data):
        scripts(data)[package]["envs"] = dict(message["env"])
    if package in script_dirs(data):
        script_dirs(data)[package] = os.path.relpath(message["out_dir"], data["rust-build-meta"]["target-directory"])


def difference(early, real, at=""):
    """Where `real` first differs from `early`, or None. Only the test binaries may be more."""
    if isinstance(early, dict) and isinstance(real, dict):
        more = [] if at == "/rust-binaries" else sorted(real.keys() - early.keys())
        for key in [*early, *more]:
            if key not in early or key not in real:
                return f"{at}/{key}"
            found = difference(early[key], real[key], f"{at}/{key}")
            if found:
                return found
        return None
    return None if early == real else at


def nextest(what, name, data, args):
    """The command `cargo nextest WHAT` on the binaries of `data`, with a report of its own."""
    base = os.path.join(PARTS, name)
    with open(f"{base}.json", "w", encoding="utf-8") as f:
        json.dump(data, f)
    with open(".config/nextest.toml", encoding="utf-8") as f:
        config = f.read()
    with open(f"{base}.toml", "w", encoding="utf-8") as f:
        f.write(f'{config}\n[store]\ndir = "{base}"\n')
    cmd = ["cargo", "nextest", what, "--binaries-metadata", f"{base}.json", "--cargo-metadata", os.path.join(PARTS, "metadata.json"),
           "--config-file", f"{base}.toml", "--profile", args.profile, "--ignore-default-filter", "-E", args.filter]
    if getattr(args, "partition", None):
        cmd += ["--partition", args.partition]
    return cmd


def processes():
    """Every process, by id: (its parent, its command). Empty where there is no /proc."""
    found = {}
    for pid in filter(str.isdigit, os.listdir("/proc") if os.path.isdir("/proc") else []):
        try:
            with open(f"/proc/{pid}/stat", encoding="utf-8", errors="replace") as f:
                parent = int(f.read().rpartition(")")[2].split()[1])
            with open(f"/proc/{pid}/cmdline", encoding="utf-8", errors="replace") as f:
                found[int(pid)] = (parent, f.read().split("\0")[:-1])
        except (OSError, ValueError, IndexError):
            continue  # it ended meanwhile
    return found


def asked(root):
    """The test programs below process `root` that are being asked for their tests, by process id."""
    found = processes()

    def below(pid):
        seen = set()
        while pid in found and pid not in seen:
            if pid == root:
                return True
            seen.add(pid)
            pid = found[pid][0]
        return False
    return {pid: command[0] for pid, (_, command) in found.items() if any(command[i:i + 3] == ASK for i in range(1, len(command))) and below(pid)}


def show_threads(pid):
    """Writes what the threads of process `pid` are doing to the log, as far as this machine tells it."""
    root = [] if os.geteuid() == 0 else ["sudo", "-n"]

    def tell(command, limit):
        try:
            out = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=limit, check=False)
            print(out.stdout.decode("utf-8", "replace")[-200_000:], flush=True)
        except (OSError, subprocess.SubprocessError) as e:
            say(f"{command[0]}: {e}")
    print(f"::group::Threads of process {pid}", flush=True)
    tell([*root, "sh", "-c", f"for t in /proc/{pid}/task/*; do echo \"$t $(cat $t/comm) $(grep State $t/status)\"; cat $t/wchan; echo; cat $t/syscall $t/stack; done"], 20)
    if not shutil.which("gdb"):
        tell([*root, "apt-get", "install", "-y", "-q", "--no-install-recommends", "gdb"], 90)
    tell([*root, "gdb", "-p", str(pid), "-batch", "-ex", "set pagination off", "-ex", "thread apply all bt 40"], 120)
    print("::endgroup::", flush=True)


class Nextest:
    """A nextest that runs, started once more if a test program hangs when asked for its tests."""

    def __init__(self, command, limit, **how):
        self.command, self.limit, self.how = command, limit, how
        self.stopped = False
        self.lock = threading.Lock()
        self.process = subprocess.Popen(command, **how)
        self.watch = threading.Thread(target=self.look, daemon=True)
        self.watch.start()

    def look(self):
        for again in (True, False):
            if not self.hangs():
                return
            code = self.process.wait()
            with self.lock:
                # With any other code tests may have run: that result stands.
                if self.stopped or not again or code != LIST_FAILED:
                    return
                say("starting it once more")
                self.process = subprocess.Popen(self.command, **self.how)

    def hangs(self):
        """Waits for the end. True when a test program hung and was stopped, which ends nextest."""
        since = {}
        while True:
            try:
                self.process.wait(min(2, self.limit / 4))
                return False
            except subprocess.TimeoutExpired:
                pass
            now, programs = time.monotonic(), asked(self.process.pid)
            since = {pid: since.get(pid, now) for pid in programs}
            stuck = [pid for pid in programs if now - since[pid] >= self.limit]
            for pid in stuck:
                print(f"::warning title=A test program hung::{programs[pid]} did not list its tests in {self.limit:g} seconds", flush=True)
                show_threads(pid)
            # One that answered while its threads were written down only was slow: it goes on.
            killed = False
            for pid in set(stuck) & asked(self.process.pid).keys():
                try:
                    os.kill(pid, signal.SIGKILL)
                    killed = True
                except ProcessLookupError:
                    pass
            if killed:
                return True

    def wait(self):
        self.watch.join()
        return self.process.wait()

    def stop(self):
        with self.lock:
            self.stopped = True
            stop(self.process)


def start(name, data, args, threads=None):
    cmd = [*nextest("run", name, data, args), "--no-tests=pass"]
    if threads:
        cmd += ["--test-threads", str(threads)]
    say(f"running the tests of {len(data['rust-binaries'])} binaries ({name})")
    return Nextest(cmd, args.list_limit)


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
    path = os.path.join(PARTS, "all-tests.json")
    # Through a shell, so that a second start begins with an empty file.
    command = ["sh", "-c", f'exec "$@" > {path}', "sh", *nextest("list", "all", real, args), "--message-format", "json"]
    code = Nextest(command, args.list_limit).wait()
    if code != 0:
        raise SystemExit(code if code > 0 else 1)
    with open(path, encoding="utf-8") as f:
        listed = json.load(f)
    want = {(suite, test) for suite, s in listed["rust-suites"].items() for test, t in s["testcases"].items()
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
    if waiting is not None:
        binaries = {named(b): b for b in early["rust-binaries"].values()}
        waiting |= scripts(early).keys() | script_dirs(early).keys()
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
            if message.get("reason") == "build-script-executed":
                take_script(early, message)
                waiting.discard(message["package_id"])
            elif message.get("reason") == "compiler-artifact" and message.get("executable"):
                if message["profile"]["test"] and built(message) in binaries:
                    binaries[built(message)]["binary-path"] = message["executable"]
                    waiting.discard(built(message))
                else:
                    waiting.discard(message["executable"])
            if not waiting:
                first = start("early", early, args, max(1, (os.cpu_count() or 1) * 7 // 10))
        code = build.wait()
        if code != 0:
            say("the build failed")
            return code if code not in (0, TESTS_FAILED) else 1
        real = real_list()
        differs = difference(early, real) if first else None
        if differs:
            say(f"the build differs from the list at {differs}: the early results are thrown away and every test runs")
            first.stop()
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
        if first:
            first.stop()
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
    r.add_argument("--partition", default=None)
    r.add_argument("--list-limit", type=float, default=120)
    args = ap.parse_args()
    return save() if args.what == "save" else run(args)


if __name__ == "__main__":
    sys.exit(main())
