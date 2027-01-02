#!/usr/bin/env python3
"""Let Cargo reuse a target directory that a Blacksmith sticky disk carries from main.

    python3 -I scripts/ci/warm_target.py prepare --target DIR [--writer] [--incremental-limit GIB] [--usage-limit SHARE]
    python3 -I scripts/ci/warm_target.py seal --target DIR

A fresh checkout gives every file the checkout's time, so Cargo, which compares a source's mtime
with the artefact built from it, would rebuild every workspace crate even when the disk holds
artefacts built from the very same source. `prepare` gives each tracked file the time its content
reached this disk instead: DIR/.warm-times keeps, for every file, its mode and blob and the time of
the first main run that had them. A file whose blob differs from that, or that is not in it, gets
the current time. So an artefact is fresh for Cargo only if it was built after every file it was
built from last changed.

That holds for each artefact by itself, whatever else a run built. The times used to be one old time
for every file that main's last run had, which said "everything on this disk was built from that
tree". A build that main's runs skip (another target directory, other features, `cargo xtask`) then
kept artefacts of an older tree that a later run took as fresh. For the same reason a main run that
fails half-way needs no care: what it did not build is older than the files that changed.

Only a writer (main) records times. With no .warm-times it can trust on the disk (see read_times)
nothing is touched: the files keep their checkout times and the workspace crates are rebuilt, as
without the disk.
A writer whose disk is more than USAGE_LIMIT full (--usage-limit) empties it first (one cold build). With
--incremental-limit it first drops rustc's incremental state once that is bigger: Cargo never removes
what it kept for an older version number or toolchain. Nothing is built again for that; the next
change of a crate checks it in full once.

`prepare` writes `warm=true` to $GITHUB_OUTPUT when the disk held a tree to compare against, and
`warm=false` otherwise, so a job can build less on a cold disk.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import time

TIMES = ".warm-times"
# The main commit whose run built this disk last and passed, for a job that wants to compile only what
# differs from it (merge-main's try-base-sha). Written by `seal`, taken away while a writer builds.
BASE = ".warm-base"
# What this script wrote before .warm-times: one tree for the whole disk (see above). A disk that has
# only these still holds good dependencies, but no workspace artefact on it can be trusted.
LEGACY = (".warm-index", ".warm-pending")
# 2001-09-09: older than any artefact a runner can have built.
OLD = 1_000_000_000
USAGE_LIMIT = 0.85


def git(*args):
    return subprocess.run(["git", *args], capture_output=True, check=True).stdout


def index_entries(raw):
    """{path: "mode blob"} from `git ls-files -s -z` output."""
    out = {}
    for rec in raw.split(b"\0"):
        if not rec:
            continue
        meta, _, path = rec.partition(b"\t")
        mode, blob, _stage = meta.split(b" ")
        out[path.decode("utf-8", "surrogateescape")] = (mode + b" " + blob).decode()
    return out


def set_time(path, t):
    try:
        os.utime(path, (t, t), follow_symlinks=False)
    except (FileNotFoundError, NotImplementedError, PermissionError):
        pass


def disk_full(target, limit):
    try:
        u = shutil.disk_usage(target)
    except OSError:
        return False
    return u.total > 0 and u.used / u.total > limit


def empty_dir(target):
    for name in os.listdir(target):
        p = os.path.join(target, name)
        if name == "lost+found":
            continue
        if os.path.isdir(p) and not os.path.islink(p):
            shutil.rmtree(p, ignore_errors=True)
        else:
            os.unlink(p)


def drop_incremental(target, limit_gib):
    """Removes DIR/<profile>/incremental of every profile once they hold more than `limit_gib` together."""
    dirs = [os.path.join(target, name, "incremental") for name in os.listdir(target)]
    dirs = [d for d in dirs if os.path.isdir(d) and not os.path.islink(d)]
    size = 0
    for d in dirs:
        for at, _, files in os.walk(d):
            size += sum(os.lstat(os.path.join(at, f)).st_blocks * 512 for f in files)
    print(f"warm-target: {size / 2**30:.1f} GiB of incremental state in {target} (limit {limit_gib:g})")
    if size > limit_gib * 2**30:
        print("warm-target: over the limit; dropping it")
        for d in dirs:
            shutil.rmtree(d, ignore_errors=True)


def output(warm):
    path = os.environ.get("GITHUB_OUTPUT")
    if path:
        with open(path, "a", encoding="utf-8") as f:
            f.write(f"warm={'true' if warm else 'false'}\n")


def prepare(target, writer, incremental_limit=None, usage_limit=USAGE_LIMIT):
    os.makedirs(target, exist_ok=True)
    try:
        u = shutil.disk_usage(target)
        print(f"warm-target: {target}: {u.used / 2**30:.1f} of {u.total / 2**30:.1f} GiB used")
    except OSError:
        pass
    if writer and disk_full(target, usage_limit):
        print(f"warm-target: {target} is over {usage_limit:.0%} full; emptying it for a cold build")
        empty_dir(target)
    elif writer and incremental_limit is not None:
        drop_incremental(target, incremental_limit)
    now = index_entries(git("ls-files", "-s", "-z"))
    t = time.time()
    seen = read_times(target)
    # A disk with any of these files was saved by main, so its dependencies can still be used.
    saved = any(os.path.exists(os.path.join(target, name)) for name in (TIMES, *LEGACY))
    if writer and os.path.exists(os.path.join(target, BASE)):
        os.unlink(os.path.join(target, BASE))
    if writer and os.path.exists(os.path.join(target, TIMES)):
        # This run builds whether or not it gets to record its times. With the last record still there,
        # what it builds could later pass for the content recorded before.
        os.unlink(os.path.join(target, TIMES))
    if seen is None:
        print(f"warm-target: no {TIMES} to trust in {target}: the workspace crates build from scratch")
        if writer:
            write_times(target, {p: [e, t] for p, e in now.items()}, {})
        output(saved)
        return
    old, old_dirs = seen["files"], seen["dirs"]
    changed = [p for p, e in now.items() if p not in old or old[p][0] != e]
    removed = [p for p in old if p not in now]
    files = {p: old[p] for p in now if p in old and old[p][0] == now[p]}
    files.update((p, [now[p], t]) for p in changed)
    # Build scripts that watch a directory read its entries' times too, so every directory that holds
    # a tracked file gets the old time, or the time a file was last removed from it.
    dirs = {"."}
    for p in now:
        d = os.path.dirname(p)
        while d and d not in dirs:
            dirs.add(d)
            d = os.path.dirname(d)
    dir_times = {d: at for d, at in old_dirs.items() if d in dirs}
    for p in removed:
        d = os.path.dirname(p)
        while d and d not in dirs:
            d = os.path.dirname(d)
        dir_times[d or "."] = t
    for p, (_entry, at) in files.items():
        set_time(p, at)
    for d in dirs:
        set_time(d, dir_times.get(d, OLD))
    # The build scripts that stamp the commit watch the git log; a new checkout always rewrites it.
    git_dir = git("rev-parse", "--git-dir").decode().strip()
    set_time(os.path.join(git_dir, "logs", "HEAD"), OLD)
    print(f"warm-target: {len(changed)} file(s) changed and {len(removed)} removed since main's last run on {target}")
    for p in sorted(changed)[:40]:
        print(f"  changed: {p}")
    if len(changed) > 40:
        print(f"  ... and {len(changed) - 40} more")
    if writer:
        write_times(target, files, dir_times)
    output(True)


def possible(at):
    """Whether `at` is a time a run can have recorded (before the year 2242, so a file can carry it)."""
    return isinstance(at, (int, float)) and 0 < at < 1 << 33


def read_times(target):
    """What .warm-times holds, or None when it is missing, damaged or not the disk's last word.

    write_times deletes the LEGACY files, so one beside .warm-times means that the script from before
    it wrote last (a re-run of an old main run). That run built from its own tree and recorded no
    times, so its artefacts are newer than files they do not have the content of."""
    if any(os.path.exists(os.path.join(target, name)) for name in LEGACY):
        return None
    try:
        with open(os.path.join(target, TIMES), encoding="utf-8") as f:
            seen = json.load(f)
        ok = all(isinstance(entry, str) and possible(at) for entry, at in seen["files"].values())
        ok = ok and all(possible(at) for at in seen["dirs"].values())
    except (FileNotFoundError, ValueError, KeyError, TypeError, AttributeError):
        return None
    return seen if ok else None


def write_times(target, files, dirs):
    """Record the times, before the build: they are true whether it passes or not."""
    path = os.path.join(target, TIMES)
    with open(f"{path}.new", "w", encoding="utf-8") as f:
        json.dump({"files": files, "dirs": dirs}, f)
    os.replace(f"{path}.new", path)
    for name in LEGACY:
        if os.path.exists(os.path.join(target, name)):
            os.unlink(os.path.join(target, name))


def seal(target):
    """This commit's build passed and its disk is about to be saved: leave the commit on it."""
    sha = git("rev-parse", "HEAD").decode().strip()
    path = os.path.join(target, BASE)
    with open(f"{path}.new", "w", encoding="utf-8") as f:
        f.write(sha + "\n")
    os.replace(f"{path}.new", path)
    print(f"warm-target: {target} sealed at {sha}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("action", choices=["prepare", "seal"])
    ap.add_argument("--target", required=True)
    ap.add_argument("--writer", action="store_true")
    ap.add_argument("--incremental-limit", type=float, metavar="GIB")
    ap.add_argument("--usage-limit", type=float, metavar="SHARE", default=USAGE_LIMIT, help="how full the disk may be, 0 to 1")
    a = ap.parse_args()
    try:
        if a.action == "prepare":
            prepare(a.target, a.writer, a.incremental_limit, a.usage_limit)
        else:
            seal(a.target)
    except (subprocess.CalledProcessError, OSError, ValueError) as e:
        # A cache is an optimisation: never fail the job over it. Without the times set, Cargo
        # rebuilds what it cannot prove fresh, which is always safe.
        print(f"warm-target: {a.action} failed ({e}); building without the warm state", file=sys.stderr)


if __name__ == "__main__":
    main()
