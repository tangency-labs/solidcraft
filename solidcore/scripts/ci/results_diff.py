#!/usr/bin/env python3
"""The nightly results check: every case's result on tonight's main against last night's.

    results_diff.py BASE HEAD [--body FILE] [--summary FILE]
    results_diff.py BASE HEAD --prs FILE --issue FILE [--summary FILE]
    results_diff.py --prune-known DIR

Pull requests and the merge queue do not run the goldens' workloads; SolidCraft's
`solidcore-nightly.yml` does, once a night, on main, and compares the results with the night
before's (nothing is committed). This script is that comparison.

`--prune-known DIR` drops from DIR's result files the cases DIR/known_failing.json lists, so a
day that lists a new known failure can bless over last night's results (the goldens binary
refuses a known-failing case that has a line).

BASE and HEAD are directories of per-unit result files (`<unit>.jsonl`, the goldens binary's
line format, `crates/goldens/README.md`). BASE is last night's run; HEAD is tonight's, blessed
into a copy of BASE, so a case whose result agrees within the harness's tolerance keeps the old
line byte for byte and only real moves differ.

What counts, and why:

* A result body that is not sound where it was, or a case that now builds into a body that is
  not sound: always a failure, whatever any PR says.
* A case that built and is refused now (an operation error, a rejection, a deferral, or a
  recorded `status` array that was all zero and no longer is, or an intersection record that
  turned into an error): valid input never becomes a refusal. A PR may make it on purpose, naming each case on its own body line
  `New refusal: <unit>/<case>: <why>`.
* Any other moved, added or removed case: expected when a PR declared it, otherwise a failure.
  One body (`--body`) declares its moves with the line `Results change: yes`. In the nightly a PR
  covers only what it names: the units of the family of a result note it adds
  (`result_versions/pending/<family>-*.txt`), the units named on its `Results change:` line, and
  with such a line the cases its body names. So nobody's note hides another PR's move.
* A case refused before that builds now is never a failure: it is listed as fixed.

`--body FILE` reads one PR body. `--prs FILE` reads the day's merged pull requests that touched
solidcore/ (a JSON list of {number, title, url, body, files}), and
`--issue FILE` writes the issue text (rows and those PRs) when anything moved. Without either,
moves and refusals are reported, not failed. Cases that break (a panic or a harness error) fail
the goldens binary itself before this runs.

Exit status: 0 pass, 1 fail, 2 usage error.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
from dataclasses import dataclass, field

MAX_LISTED = 40
# GitHub refuses a comment over 65,536 characters; the workflow adds a few lines of its own.
MAX_TEXT = 55_000


def load(path: str) -> dict[str, dict]:
    """Case name to its line (without the name), or {} for a missing file."""
    cases: dict[str, dict] = {}
    if not os.path.exists(path):
        return cases
    with open(path, encoding="utf-8") as f:
        for i, line in enumerate(f):
            if i == 0 or not line.strip():
                continue
            row = json.loads(line)
            name = row.pop("case")
            row.pop("input_hash", None)
            cases[name] = row
    return cases


def _nonzero(v, first_only: bool) -> bool:
    """Whether a recorded status holds a non-zero code: every entry, or with `first_only` the
    first (a status followed by counts). A long array is kept as its length and measures,
    `{"n", "m": [sum, abs, ...]}` or `{"n", "sum", "moment"}`: its `abs` (or sum and moment)."""
    if isinstance(v, list):
        entries = v[:1] if first_only else v
        return any(x not in (0, 0.0) for x in entries)
    if isinstance(v, dict) and not first_only:
        measures = v.get("m")
        if isinstance(measures, list) and len(measures) > 1:
            return measures[1] not in (0, 0.0)
        return any(v.get(k) not in (None, 0, 0.0) for k in ("sum", "moment"))
    return False


def _status_key(key: str) -> bool | None:
    """How a key records the case's own status: True for a status followed by other values
    (`status_and_state`, `api_status_vertex_edge_face_counts`: its first entry), False for a key
    that is a status (`status`, `mass_status`, `e0status`: every entry), None for anything else,
    lists of sub-item statuses (`statuses`, `ids_statuses`) included."""
    last = key.rsplit(".", 1)[-1]
    if last.endswith("status"):
        return False
    if last.startswith("status_") or last.startswith("api_status_"):
        return True
    return None


def refused(row: dict) -> bool:
    """Whether a case's result is a refusal of any kind (see the module doc)."""
    if row.get("error") or row.get("rejected") or row.get("deferred"):
        return True
    for kind in ("ints", "values"):
        for key, v in (row.get(kind) or {}).items():
            how = _status_key(key)
            if how is not None and _nonzero(v, how):
                return True
    return False


def record_error(row: dict) -> bool:
    """Whether a flat record `rec` (the intersection units) holds an error: `[-2.0]` alone is
    their REJECTED, 1001 the status of a kernel error. A long record is kept as measures, whose
    last one is its largest value. Such a number can also be an input's, so only a move into or
    out of it says something, never the row alone."""
    rec = (row.get("values") or {}).get("rec")
    if isinstance(rec, dict):
        measures = rec.get("m")
        return isinstance(measures, list) and len(measures) == 6 and measures[5] == 1001.0
    return isinstance(rec, list) and (rec == [-2.0] or 1001.0 in rec)


@dataclass
class Report:
    new_refusals: list[str] = field(default_factory=list)
    new_unsound: list[str] = field(default_factory=list)
    fixed: list[str] = field(default_factory=list)
    moved: list[str] = field(default_factory=list)
    added: list[str] = field(default_factory=list)
    removed: list[str] = field(default_factory=list)
    detail: dict[str, str] = field(default_factory=dict)


def _results(row: dict | None) -> dict | None:
    """The row without its `soundness` field, which is never a move: only a truth."""
    if row is None:
        return None
    return {k: v for k, v in row.items() if k != "soundness"}


def _unsound(row: dict | None) -> bool | None:
    """Whether a row records a result body that is not sound, or None when it records none."""
    s = (row or {}).get("soundness")
    if not isinstance(s, dict):
        return None
    return s.get("unsound", 0) > 0


def _became_unsound(b: dict | None, h: dict) -> bool:
    """A body that was sound before and is not now, or a case that builds now (where the base
    refused it or did not have it) into a body that is not sound: the open, zero-volume
    bodies of #17716 are the second kind."""
    if not _unsound(h) or refused(h):
        return False
    if b is None or refused(b):
        return True
    return _unsound(b) is False


def _short(v) -> str:
    t = json.dumps(v, separators=(",", ":"))
    return t if len(t) <= 60 else t[:57] + "..."


def row_diff(b: dict | None, h: dict | None) -> str:
    """What differs between two rows, field by field (a dict field one level down)."""
    b, h = b or {}, h or {}
    out: list[str] = []
    for k in sorted(set(b) | set(h)):
        bv, hv = b.get(k), h.get(k)
        if bv == hv:
            continue
        if isinstance(bv, dict) and isinstance(hv, dict):
            for sk in sorted(set(bv) | set(hv)):
                if bv.get(sk) != hv.get(sk):
                    out.append(f"{k}.{sk}: {_short(bv.get(sk))} -> {_short(hv.get(sk))}")
        else:
            out.append(f"{k}: {_short(bv)} -> {_short(hv)}")
    return "; ".join(out[:4]) + (f"; ... {len(out) - 4} more" if len(out) > 4 else "")


def compare(base_dir: str, head_dir: str) -> Report:
    rep = Report()
    files = {f for d in (base_dir, head_dir) for f in os.listdir(d) if f.endswith(".jsonl")}
    for f in sorted(files):
        unit = f[: -len(".jsonl")]
        base, head = load(os.path.join(base_dir, f)), load(os.path.join(head_dir, f))
        if base == head:
            continue
        for case in sorted(set(base) | set(head)):
            b, h = base.get(case), head.get(case)
            name = f"{unit}/{case}"
            if h is not None and _became_unsound(b, h):
                rep.new_unsound.append(name)
            b, h = _results(b), _results(h)
            if b == h:
                continue
            rep.detail[name] = row_diff(b, h)
            if b is None:
                rep.added.append(name)
            elif h is None:
                rep.removed.append(name)
            elif not refused(b) and (refused(h) or (record_error(h) and not record_error(b))):
                rep.new_refusals.append(name)
            elif not refused(h) and (refused(b) or (record_error(b) and not record_error(h))):
                rep.fixed.append(name)
            else:
                rep.moved.append(name)
    return rep


def declared(body: str) -> tuple[bool, set[str]]:
    """`Results change: yes` and the cases named on `New refusal:` lines of a PR body."""
    yes = re.search(r"^\s*Results change:\s*yes\b", body, re.IGNORECASE | re.MULTILINE) is not None
    refusals = set(re.findall(r"^\s*New refusal:\s*(\S+?):?\s", body + "\n", re.MULTILINE))
    return yes, refusals


NOTE = re.compile(r"(?:^|/)result_versions/pending/([a-z]+)-[^/]*\.txt$")
# The result family of each group of units that runs whole operations. The others (intersections,
# topology, surfaces) are shared by every family, so only their own name declares them.
FAMILY = {"blend": "blend", "boolean": "boolean", "offset": "offset", "primitive": "make", "sweep": "make"}


def note_families(pr: dict) -> set[str]:
    """The families of the result notes a pull request adds."""
    return {m[1] for f in pr.get("files") or [] if (m := NOTE.search(f))}


def covers(pr: dict, name: str) -> bool:
    """Whether a pull request declares the move of `<unit>/<case>`."""
    unit, case = name.split("/", 1)
    if FAMILY.get(unit.split(".")[0]) in note_families(pr):
        return True
    body = pr.get("body") or ""
    lines = re.findall(r"^\W*(?:Saved )?results change:(?!\s*(?:no|none)\b).*", body, re.MULTILINE | re.IGNORECASE)
    if not lines:
        return False

    def says(word: str, text: str) -> bool:
        return re.search(rf"(?<![\w.]){re.escape(word)}(?![\w/]|\.\w)", text) is not None

    # A whole unit only on the line itself: a test report further down that names one moved case
    # of a unit would else cover them all. `gen0012` and `mat0064` are names in many units, so
    # they count only with their unit.
    if any(says(unit, line) for line in lines) or says(name, body):
        return True
    return not re.fullmatch(r"[a-z]+\d+", case) and says(case, body)


def run(base_dir: str, head_dir: str, body: str | None, prs: list[dict] | None = None) -> tuple[bool, list[str]]:
    """Whether the moves fail, and the report's lines. With `prs`, each declares only its own."""
    rep = compare(base_dir, head_dir)
    out: list[str] = []
    failed = False
    yes, named = declared(body) if body is not None else (False, set())

    def section(title: str, names: list[str]) -> None:
        if not names:
            return
        out.append(f"{title}: {len(names)}")
        out.extend(f"  {n}" for n in names[:MAX_LISTED])
        if len(names) > MAX_LISTED:
            out.append(f"  ... {len(names) - MAX_LISTED} more")

    section("result body no longer sound (closed, manifold, Level 2 check clean, positive volume)", rep.new_unsound)
    if rep.new_unsound:
        failed = True
        out.append(
            "FAIL: a result body is not sound where it was, or a case now builds into a body "
            "that is not sound. No PR line waives this: fix it, or list the case as known failing "
            "with its issue."
        )
    undeclared = [n for n in rep.new_refusals if n not in named]
    section("valid input now refused (built before)", rep.new_refusals)
    if undeclared and body is not None:
        failed = True
        out.append(
            "FAIL: valid input became a refusal. Fix it, or name each case on its own PR body line "
            "`New refusal: <unit>/<case>: <why>`."
        )
    moves = rep.moved + rep.added + rep.removed
    section("results moved past the tolerance", rep.moved)
    section("cases added", rep.added)
    section("cases removed", rep.removed)
    section("refused before, built now", rep.fixed)
    if prs is not None:
        loose = [n for n in moves if not any(covers(p, n) for p in prs)]
        section("moved and declared by no pull request", loose)
        if loose:
            failed = True
            out.append(
                "FAIL: no pull request declares these moves, by a result note of their family or by "
                "naming them. Find the change that made them: they are right and get declared, or "
                "they are a regression."
            )
    elif moves and body is not None and not yes:
        failed = True
        out.append(
            "FAIL: results moved and the PR body does not say `Results change: yes`. A change that "
            "means to move results says so on that line, with why and the pictures; one that does "
            "not (a speed-up, a refactor) must leave every result as it was."
        )
    if not (rep.new_refusals or rep.new_unsound or moves or rep.fixed):
        out.append("every case's result is the base's")
    elif body is None:
        out.append("report only (no pull request body here)")
    return failed, out


def issue_text(base_dir: str, head_dir: str, prs: list[dict]) -> tuple[bool, str | None]:
    """The nightly check: whether it fails, and the issue text (None when nothing moved)."""
    body = "\n".join(p.get("body") or "" for p in prs)
    failed, lines = run(base_dir, head_dir, body, prs)
    rep = compare(base_dir, head_dir)
    if not (rep.new_refusals or rep.new_unsound or rep.moved or rep.added or rep.removed or rep.fixed):
        return failed, None
    out = ["### What moved", "", "```", *lines, "```", ""]
    rows = [n for n in rep.new_unsound + rep.new_refusals + rep.moved + rep.fixed if n in rep.detail]
    if rows:
        out += ["### The rows", "", "```"]
        out += [f"{n}: {rep.detail[n]}" for n in rows[:MAX_LISTED]]
        if len(rows) > MAX_LISTED:
            out.append(f"... {len(rows) - MAX_LISTED} more (the run's artifact has every file)")
        out += ["```", ""]
    out += ["### Pull requests merged since the last run that touched solidcore/", ""]
    if not prs:
        out.append("None: nothing merged explains a move, so every move is unexpected.")
    for p in prs:
        yes, named = declared(p.get("body") or "")
        notes = note_families(p)
        says = "declares `Results change: yes`" if yes else "declares no results change"
        if notes:
            says += ", result notes: " + ", ".join(sorted(notes))
        if named:
            says += ", new refusals: " + ", ".join(sorted(named))
        # Through redirect.github.com and with the title as code, so that a night with 150 pull
        # requests leaves no "mentioned" entry on each of them and on the issues in their titles.
        url = p["url"].replace("https://github.com/", "https://redirect.github.com/")
        title = p["title"].replace("`", "'")
        out.append(f"- [{p['number']}]({url}) `{title}`: {says}")
    out.append("")
    out.append(
        "Declared moves are expected. Anything else is a regression to fix or to explain on the "
        "PR that caused it."
        if failed
        else "Every move was declared by a PR above, so this is expected."
    )
    text = "\n".join(out) + "\n"
    if len(text) > MAX_TEXT:
        text = text[: text.rfind("\n", 0, MAX_TEXT)] + "\n\nCut here: too long for one comment. The run's artifact has every file.\n"
    return failed, text


def prune_known(d: str) -> int:
    """Drops the listed known failures' lines from `d`'s result files; returns how many."""
    path = os.path.join(d, "known_failing.json")
    if not os.path.exists(path):
        return 0
    with open(path, encoding="utf-8") as f:
        known = json.load(f)
    dropped = 0
    for unit, cases in known.items():
        p = os.path.join(d, f"{unit}.jsonl")
        if not os.path.exists(p):
            continue
        with open(p, encoding="utf-8") as f:
            lines = f.read().splitlines()
        kept = lines[:1] + [l for l in lines[1:] if json.loads(l).get("case") not in cases]
        dropped += len(lines) - len(kept)
        with open(p, "w", encoding="utf-8") as f:
            f.write("\n".join(kept) + "\n")
    return dropped


def main(argv: list[str]) -> int:
    if argv[:1] == ["--prune-known"] and len(argv) == 2:
        print(f"results_diff: dropped {prune_known(argv[1])} known-failing line(s)")
        return 0
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("base")
    ap.add_argument("head")
    ap.add_argument("--body", help="file holding the pull request's body (omit outside a PR)")
    ap.add_argument("--summary", help="also append the report to this file (GITHUB_STEP_SUMMARY)")
    ap.add_argument("--prs", help="JSON list of the merged PRs (number, title, url, body): nightly")
    ap.add_argument("--issue", help="with --prs, write the issue text here when anything moved")
    a = ap.parse_args(argv)
    if bool(a.prs) != bool(a.issue) or (a.prs and a.body):
        print("results_diff: --prs and --issue go together, without --body", file=sys.stderr)
        return 2
    for d in (a.base, a.head):
        if not os.path.isdir(d):
            print(f"results_diff: no directory {d}", file=sys.stderr)
            return 2
    if a.prs:
        with open(a.prs, encoding="utf-8") as f:
            prs = json.load(f)
        failed, text = issue_text(a.base, a.head, prs)
        with open(a.issue, "w", encoding="utf-8") as f:
            f.write(text or "")
        report = text or "every case's result is last night's\n"
        sys.stdout.write(report)
        if a.summary:
            with open(a.summary, "a", encoding="utf-8") as f:
                f.write("## Results against last night\n\n" + report)
        return 1 if failed else 0
    body = None
    if a.body:
        with open(a.body, encoding="utf-8") as f:
            body = f.read()
    failed, lines = run(a.base, a.head, body)
    text = "\n".join(lines) + "\n"
    sys.stdout.write(text)
    if a.summary:
        with open(a.summary, "a", encoding="utf-8") as f:
            f.write("### Results against the base\n\n```\n" + text + "```\n")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
