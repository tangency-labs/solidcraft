#!/usr/bin/env python3
"""Write down how much memory a CI job used at most, and what used it then.

    python3 -I scripts/ci/memory_peak.py FILE &

Looks every 5 seconds until the job ends. At each new peak, in whole GB, FILE gets one line: the
peak, the minute it was reached, and what the biggest programs were (a compiler by its crate, other
programs by their own name). ci.yml puts the line into a notice at the end of the job.
"""
import re
import subprocess
import sys
import time

BIGGEST = 6


def used_gb():
    with open("/proc/meminfo", encoding="ascii") as f:
        kb = {k: int(v.split()[0]) for k, v in (line.split(":") for line in f)}
    return (kb["MemTotal"] - kb["MemAvailable"]) // 2**20


def name(args):
    """A program's name for the notice, from its command line; letters, digits, _ . and - only."""
    program = re.sub(r"[^\w.-]", "", args[0].rsplit("/", 1)[-1], flags=re.ASCII)
    if "--crate-name" in args[:-1]:
        crate = re.sub(r"\W", "", args[args.index("--crate-name") + 1], flags=re.ASCII)
        return f"{program} {crate}{' (tests)' if '--test' in args else ''}"
    return program


def biggest(ps):
    """`ps -eo rss=,args=` as text: how many compilers and linkers run, and the biggest programs."""
    rows = [line.split() for line in ps.splitlines()]
    rows = sorted(((int(r[0]), name(r[1:])) for r in rows if len(r) > 1), reverse=True)
    compilers = sum(n.startswith("rustc ") for _, n in rows)
    linkers = sum(re.search(r"(^|[.-])(ld|lld|mold)$", n) is not None for _, n in rows)
    top = ", ".join(f"{n} {kb / 2**20:.1f} GB" for kb, n in rows[:BIGGEST])
    return f"{compilers} compilers and {linkers} linkers ran; the biggest: {top}"


def main():
    start, peak = time.time(), 0
    while True:
        try:
            used = used_gb()
            if used > peak:
                ps = subprocess.run(["ps", "-ww", "-eo", "rss=,args="], capture_output=True, text=True, errors="replace", check=True).stdout
                line = f"{used} GB in minute {(time.time() - start) / 60:.0f}, when {biggest(ps)}"
                with open(sys.argv[1], "w", encoding="utf-8") as f:
                    f.write(line + "\n")
                peak = used
        except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as e:
            print(f"memory_peak: {e}", file=sys.stderr)
        time.sleep(5)


if __name__ == "__main__":
    main()
