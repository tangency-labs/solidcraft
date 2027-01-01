#!/usr/bin/env python3
"""The speed gate over weeks (.github/workflows/kernel-speed-nightly.yml, #46303).

The nightly compares main with the night before and reports a case from 2x slower. A smaller step
is not reported, and the next night it is the base, so small steps add up unseen. On Sundays
tonight's main therefore also runs beside its build of a week before, and on the first Sunday of a
month beside that of four weeks before, each pair on one runner and at a lower limit
(`kernel-cases --slower-than`). This picks those builds, and writes the issue text: each slower
case with the night its time jumped, read from what every night recorded.

    python3 -I scripts/ci/kernel_speed_long_term.py pick --runs FILE --today DATE [--spans "week month"]
    python3 -I scripts/ci/kernel_speed_long_term.py nights --runs FILE --run-id ID --bases "week=SHA month=SHA"
    python3 -I scripts/ci/kernel_speed_long_term.py report --runs FILE --run-id ID --bases "week=SHA month=SHA" \
        --results DIR --nights DIR --limit 1.5 --repo OWNER/NAME --run-url URL --out FILE

FILE holds the workflow's runs on main, `[{"id", "head_sha", "created_at"}]`. `pick` prints, for each
span due on DATE, a line `<span> <run id>...`, the nearest run first. `nights` prints the runs whose
recorded results, and the commit they were compared with, `report` reads from `DIR/<run id>/`. Tests: test_kernel_speed_long_term.py.
"""

import argparse
import datetime
import glob
import json
import os
import re
import statistics
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from kernel_speed_nightly import merged_prs  # noqa: E402

# Each span's age in days, and how the text names it.
SPANS = {"week": (7, "a week before"), "month": (28, "four weeks before")}
# A span's build may be this many days older or younger: a night may have kept none.
SLACK = 3
# A night's step: this many times and seconds slower than the night before, on one runner...
STEP_FACTOR, STEP_MIN_S = 1.2, 0.1
# GitHub takes 65,536 characters: each of the two tables stops at the first number, and the lists
# of pull requests, which give way to a link, at the second.
MAX_TABLE = 25_000
MAX_BODY = 60_000
# The paths whose change makes main run the rig (kernel-rig.yml's push filter).
RIG = ".github/workflows/kernel-rig.yml"


def day(run):
    return datetime.date.fromisoformat(run["created_at"][:10])


def name(date):
    return f"{date.day} {date:%B}"


def due(today, asked=""):
    """The spans to compare on `today`: the ones `asked` for by hand, or a week on Sundays and a
    month too on a month's first Sunday."""
    if asked.split():
        unknown = [s for s in asked.split() if s not in SPANS]
        if unknown:
            raise SystemExit(f"unknown span {unknown[0]}: give {' or '.join(SPANS)}")
        return [s for s in SPANS if s in asked.split()]
    if today.isoweekday() != 7:
        return []
    return ["week", "month"] if today.day <= 7 else ["week"]


def pick(runs, today, asked=""):
    """`[(span, run ids)]`: for each span due, the runs about that old, the nearest first."""
    out = []
    for span in due(today, asked):
        target = today - datetime.timedelta(days=SPANS[span][0])
        off = lambda run: abs((day(run) - target).days)  # noqa: E731
        out.append((span, [run["id"] for run in sorted(runs, key=off) if off(run) <= SLACK]))
    return out


def since(runs, run_id, sha):
    """The runs after the one that built `sha`, up to `run_id`, oldest first, each with the commit
    it was compared with: the nights between the two builds."""
    runs = sorted((r for r in runs if r["id"] <= run_id), key=lambda r: r["id"])
    first = next((i for i, r in enumerate(runs) if r["head_sha"] == sha), None)
    return [] if first is None else runs[first + 1 :]


def bases(text):
    """`week=SHA month=SHA` as a dictionary, in the spans' order."""
    given = dict(part.split("=", 1) for part in text.split())
    return {span: given[span] for span in SPANS if given.get(span)}


def read(folder):
    """Every case's record in the perf.json files under `folder`; a file cut short has none."""
    out = {}
    for path in sorted(glob.glob(os.path.join(folder, "**", "perf.json"), recursive=True)):
        try:
            with open(path, encoding="utf-8") as f:
                out.update({record["case"]: record for record in json.load(f)})
        except (json.JSONDecodeError, TypeError, KeyError):
            print(f"::warning::{path} can't be read")
    return out


def compared_with(folder):
    """The commit a night's cases ran beside, as its runs wrote it with their results, or None."""
    for path in sorted(glob.glob(os.path.join(folder, "**", "BASE_SHA"), recursive=True)):
        with open(path, encoding="utf-8") as f:
            sha = f.read().strip()
        if re.fullmatch("[0-9a-f]{40}", sha):
            return sha
    return None


def seconds(record):
    """A record's fastest run on the older and on the newer build, or None when one has no time."""
    then, now = record.get("base_seconds"), record.get("pr_seconds")
    return (min(then), min(now)) if then and now else None


def jumps(times):
    """The nights a case's time stepped up and stayed up, as `(night, then, now)`, the largest step
    first. `times` holds every night's `(night, then, now)` in order. Both times of a night are from
    one runner, so their ratio is not the runner's; but most nights time a case once, so a step
    counts only when the times after it are higher than those before it by as much. A step that a later
    night took back whole is left out: it is no part of what is slower tonight."""

    def higher(a, b):
        return b > a * STEP_FACTOR and b - a >= STEP_MIN_S

    def taken_back(i, old):
        """Whether a night after the `i`th fell back to `old`, and the next one found it there too."""
        for j in range(i + 1, len(times)):
            _, then, now = times[j]
            again = times[j + 1][1] if j + 1 < len(times) else now
            if higher(now, then) and not higher(old, now) and not higher(old, again):
                return True
        return False

    out = []
    for i, (night, then, now) in enumerate(times):
        before = [t for _, t, _ in times[: i + 1]] + [n for _, _, n in times[:i]]
        after = [n for _, _, n in times[i:]] + [t for _, t, _ in times[i + 1 :]]
        low, high = statistics.median(before), statistics.median(after)
        if higher(then, now) and higher(low, high) and not taken_back(i, then):
            out.append((night, then, now))
    return sorted(out, key=lambda step: step[1] - step[2])


def rig_paths(workflow):
    """The paths of a workflow text's push filter, as git pathspecs."""
    lines = workflow.split("\n  push:\n", 1)[1].split("\n  workflow_call:", 1)[0].splitlines()
    return [":(glob)" + line.strip()[3:-1] for line in lines if line.startswith('      - "') and line.endswith('"')]


def git_subjects(then, now):
    """The subjects of main's commits after `then` up to `now` that change what the rig grades."""
    with open(RIG, encoding="utf-8") as f:
        paths = rig_paths(f.read())
    command = ["git", "log", "--first-parent", "--format=%s", f"{then}..{now}", "--", *paths]
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout


def report(runs, run_id, base_of, results, nights, compared, limit, repo, run_url, subjects=git_subjects):
    """`(issue text, number of cases)`. `results` maps a span to its records by case, `nights` a run
    id to that night's and `compared` to the commit they ran beside; `subjects(then, now)` gives
    main's commit subjects between two commits."""
    by_id = {run["id"]: run for run in runs}
    tonight = by_id[run_id]
    lines, found, jumped = [], 0, {}
    for span, sha in base_of.items():
        between = [run for run in since(runs, run_id, sha) if nights.get(run["id"])]
        slower = {case: r for case, r in results.get(span, {}).items() if r.get("fails") and not r.get("accepted")}
        if not slower:
            continue
        found += len(slower)
        # The first night at that commit, where `since` starts too: main may have stood still for more.
        built = min((run for run in runs if run["head_sha"] == sha), key=lambda run: run["id"], default=None)
        age = SPANS[span][1]
        lines += [
            f"### Against main of {age}" + (f", {name(day(built))}" if built else "") + f" ({sha[:10]})",
            "",
            f"| Case | What changed | Time tonight ({age}) | The night it jumped |",
            "|---|---|---|---|",
        ]
        size = 0
        for shown, (case, record) in enumerate(sorted(slower.items())):
            if size > MAX_TABLE:
                lines.append(f"| {len(slower) - shown} more, in [the run]({run_url})'s results | | | |")
                break
            pair = seconds(record)
            time = f"{pair[1]:.2f} s ({pair[0]:.2f} s)" if pair else ""
            times = [(run, *seconds(nights[run["id"]][case])) for run in between if case in nights[run["id"]] and seconds(nights[run["id"]][case])]
            steps = jumps(times)
            for run, _, _ in steps:
                jumped[run["id"]] = run
            where = "; ".join(f"{name(day(run))}: {then:.2f} s to {now:.2f} s" for run, then, now in steps)
            what = "; ".join(record["fails"]).replace("|", "/")
            lines.append(f"| `{case}` | {what} | {time} | {where or 'no single night: smaller steps, or not its time'} |")
            size += len(lines[-1]) + 1
        lines.append("")
    if not found:
        return "", 0
    spans = " and ".join(f"its build of {SPANS[s][1]} ({sha[:10]})" for s, sha in base_of.items() if results.get(s))
    head = [
        f"The speed gate ran main at {tonight['head_sha'][:10]} beside {spans}, each pair of builds on one runner "
        f"([run]({run_url})). These cases got slower over that time: more than {limit:g}x and 0.25 s after repeated runs, or "
        "with a much worse output. The nightly gate compares one night with the next and reports only steps over 2x, "
        "so smaller ones add up without a word from it.",
        "",
    ]
    tail = [
        "To see one case on your machine, with main checked out at tonight's commit: `cargo xtask perf --base-commit "
        f"<the older commit> --area <area> --slower-than {limit:g}` (or `--ladder` for its cases).",
    ]
    # Main's commits before each night a time jumped: whoever looks starts there.
    size = len("\n".join(head + lines + tail))
    for run in sorted(jumped.values(), key=lambda run: run["id"]):
        then, note = compared.get(run["id"]), []
        if not then:
            # Recorded before the nights kept that commit: no later than the last night with results.
            earlier = [r for r in runs if r["id"] < run["id"] and nights.get(r["id"])] or [r for r in runs if r["id"] < run["id"]]
            then = max(earlier, key=lambda r: r["id"])["head_sha"]
            note = ["That night did not record the commit it was compared with, so this starts at the last night with results and can name too many.", ""]
        compare = f"https://github.com/{repo}/compare/{then[:10]}...{run['head_sha'][:10]}"
        prs = [f"- https://github.com/{repo}/pull/{n}: {subject}" for n, subject in merged_prs(subjects(then, run["head_sha"]))]
        block = [
            f"<details><summary>Merged before the night of {name(day(run))}, where the kernel cases reach: {len(prs)} pull requests</summary>",
            "",
            *note,
            *prs,
            "",
            f"[Everything merged before that night]({compare})",
            "",
            "</details>",
            "",
        ]
        size += len("\n".join(block)) + 1
        if size > MAX_BODY:
            block = [f"[Everything merged before the night of {name(day(run))}]({compare})", "", *note]
        lines += block
    return "\n".join(head + lines + tail) + "\n", found


def main():
    p = argparse.ArgumentParser()
    p.add_argument("what", choices=["pick", "nights", "report"])
    p.add_argument("--runs", required=True)
    p.add_argument("--today")
    p.add_argument("--spans", default="")
    p.add_argument("--run-id", type=int)
    p.add_argument("--bases", default="")
    p.add_argument("--results")
    p.add_argument("--nights")
    p.add_argument("--limit", type=float)
    p.add_argument("--repo")
    p.add_argument("--run-url")
    p.add_argument("--out")
    a = p.parse_args()
    with open(a.runs, encoding="utf-8") as f:
        runs = json.load(f)
    if a.what == "pick":
        for span, ids in pick(runs, datetime.date.fromisoformat(a.today), a.spans):
            print(span, *ids)
        return 0
    base_of = bases(a.bases)
    ids = sorted({run["id"] for sha in base_of.values() for run in since(runs, a.run_id, sha)})
    if a.what == "nights":
        print(*ids)
        return 0
    results = {span: read(os.path.join(a.results, span)) for span in base_of}
    nights = {i: read(os.path.join(a.nights, str(i))) for i in ids}
    compared = {i: compared_with(os.path.join(a.nights, str(i))) for i in ids}
    text, found = report(runs, a.run_id, base_of, results, nights, compared, a.limit, a.repo, a.run_url)
    with open(a.out, "w", encoding="utf-8") as f:
        f.write(text)
    print(f"kernel_speed_long_term: {len(results)} span(s), {len(ids)} night(s), {found} case(s) slower or worse")
    if os.environ.get("GITHUB_OUTPUT"):
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as f:
            f.write(f"findings={found}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
