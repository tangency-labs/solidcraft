#!/usr/bin/env python3
"""The nightly speed gate's report (.github/workflows/kernel-speed-nightly.yml).

Tonight's main and last night's run every kernel rig case side by side on one runner
(xtask/src/kernel_perf.rs, `--base-cli`); each shard writes perf.json. This reads them and writes
the issue text for every case that got dramatically slower or worse and no acceptance in
tests/kernel-cases/SLOWDOWNS_ACCEPTED covers, with the pull requests merged between the two
commits, so whoever looks can find the change that did it.

    python3 -I scripts/ci/kernel_speed_nightly.py --perf-dir DIR --base SHA --head SHA \
        --repo OWNER/NAME --run-url URL --out FILE

prints `findings=N` (also to $GITHUB_OUTPUT when set). `--self-test` checks the parsing.
"""

import argparse
import glob
import json
import os
import re
import subprocess
import sys


def findings(perf_files):
    """(case, what, seconds) for every case that failed and is not accepted, or whose result changed
    without a new result number, from the shards' perf.json files, sorted by case."""
    out = {}
    for path in perf_files:
        with open(path, encoding="utf-8") as f:
            try:
                runs = json.load(f)
            except json.JSONDecodeError:
                continue
        for run in runs if isinstance(runs, list) else []:
            what = []
            if run.get("unversioned"):
                what.append(run["unversioned"])
            if run.get("fails") and not run.get("accepted"):
                what.extend(run["fails"])
            if not what:
                continue
            seconds = ""
            now, then = run.get("pr_seconds") or [], run.get("base_seconds") or []
            if now and then:
                seconds = f"{min(now):.2f} s (last night {min(then):.2f} s)"
            out[run.get("case", "?")] = ("; ".join(what), seconds)
    return [(case, what, seconds) for case, (what, seconds) in sorted(out.items())]


PR = re.compile(r"#(\d+)")


def merged_prs(log):
    """The pull requests in `git log --first-parent --format=%s` output: the first #N of each line,
    in the order given, once each, with the line."""
    seen, out = set(), []
    for line in log.splitlines():
        m = PR.search(line)
        if m and m.group(1) not in seen:
            seen.add(m.group(1))
            out.append((int(m.group(1)), line.strip()))
    return out


def body(found, prs, base, head, repo, run_url):
    lines = [
        f"The nightly speed gate ran main at {head[:10]} against last night's main at {base[:10]}, "
        f"both builds on the same runner ([run]({run_url})). These cases got dramatically slower or worse "
        "(more than 2x and 0.25 s slower after repeated runs, an open or much denser mesh, many more faces "
        "or kernel calls, or another result without a new result number):",
        "",
        "| Case | What changed | Time tonight |",
        "|---|---|---|",
    ]
    for case, what, seconds in found:
        lines.append(f"| `{case}` | {what.replace('|', '/')} | {seconds} |")
    lines += ["", f"Pull requests merged since last night ({len(prs)}):", ""]
    if prs:
        lines += [f"- https://github.com/{repo}/pull/{n}: {subject}" for n, subject in prs]
    else:
        lines.append("- none found on main's first-parent line")
    lines += [
        "",
        "To see one case on your machine, with main checked out at the commit of a pull request above: "
        "`cargo xtask perf --area <area>` (or `--ladder`) compares it with the commit before. A slowdown "
        "worth its price goes in `tests/kernel-cases/SLOWDOWNS_ACCEPTED` with a maintainer's `slowdown-accepted` label.",
    ]
    return "\n".join(lines) + "\n"


def self_test():
    import tempfile

    with tempfile.TemporaryDirectory() as d:
        a = os.path.join(d, "a.json")
        with open(a, "w", encoding="utf-8") as f:
            json.dump(
                [
                    {"case": "fillets/1", "fails": ["slower: 3.00 s vs 1.00 s (3.0×)"], "accepted": False,
                     "pr_seconds": [3.1, 3.0], "base_seconds": [1.0, 1.1]},
                    {"case": "fillets/2", "fails": ["slower"], "accepted": True},
                    {"case": "fillets/3", "fails": [], "warns": ["slower: 1.4×"]},
                    {"case": "fillets/4", "fails": [], "unversioned": "result changed without a new result number"},
                ],
                f,
            )
        bad = os.path.join(d, "b.json")
        with open(bad, "w", encoding="utf-8") as f:
            f.write("not json")
        got = findings([a, bad])
        assert [c for c, _, _ in got] == ["fillets/1", "fillets/4"], got
        assert got[0][2] == "3.00 s (last night 1.00 s)", got
    prs = merged_prs("Merge #28682: Kernel: faster (#28600)\nFix a typo\nMerge #28682: again\nSketch: x (#123)\n")
    assert prs == [(28682, "Merge #28682: Kernel: faster (#28600)"), (123, "Sketch: x (#123)")], prs
    text = body([("a/b", "x | y", "")], prs, "a" * 40, "b" * 40, "o/r", "https://run")
    assert "| `a/b` | x / y |  |" in text and "https://github.com/o/r/pull/28682" in text, text
    print("kernel_speed_nightly: self-test passed")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--self-test", action="store_true")
    p.add_argument("--perf-dir")
    p.add_argument("--base")
    p.add_argument("--head")
    p.add_argument("--repo")
    p.add_argument("--run-url")
    p.add_argument("--out")
    a = p.parse_args()
    if a.self_test:
        self_test()
        return 0
    files = sorted(glob.glob(os.path.join(a.perf_dir, "**", "perf.json"), recursive=True))
    found = findings(files)
    log = subprocess.run(
        ["git", "log", "--first-parent", "--format=%s", f"{a.base}..{a.head}"], capture_output=True, text=True, check=True
    ).stdout
    with open(a.out, "w", encoding="utf-8") as f:
        f.write(body(found, merged_prs(log), a.base, a.head, a.repo, a.run_url))
    print(f"kernel_speed_nightly: {len(files)} perf.json file(s), {len(found)} case(s) slower or worse")
    line = f"findings={len(found)}"
    print(line)
    if os.environ.get("GITHUB_OUTPUT"):
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as f:
            f.write(line + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
