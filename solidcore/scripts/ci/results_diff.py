#!/usr/bin/env python3
"""The results gate: every case's result on this change against main's, with nothing committed.

    results_diff.py BASE HEAD [--body FILE] [--summary FILE]
    results_diff.py --prune-known DIR

`--prune-known DIR` drops from DIR's result files the cases DIR/known_failing.json lists, so a
change that lists a new known failure can bless over main's results (the goldens binary refuses
a known-failing case that has a line).

BASE and HEAD are directories of per-unit result files (`<unit>.jsonl`, the goldens binary's
line format, `crates/goldens/README.md`). BASE is main's run, written by `goldens --all --bless
--goldens-dir BASE` into an empty directory; HEAD is this change's run, blessed into a copy of
BASE, so a case whose result agrees with main's within the harness's tolerance keeps main's line
byte for byte and only real moves differ.

What fails, and why:

* A case that built on main and is refused here (an operation error, a rejection, a deferral, or
  a recorded `status` array that was all zero and no longer is): valid input never becomes a
  refusal. The change may still make it on purpose, naming each case on its own PR body line
  `New refusal: <unit>/<case>: <why>`, which the reviewer reads.
* With `--body` (a pull request): any other moved, added or removed case, unless the body has the
  line `Results change: yes` (with the why and the pictures the PR template asks for). A change
  that says nothing about its results must not move any.
* A case refused on main that builds here is never a failure: it is listed as fixed.

Without `--body` (a merge group, a batch, main), moves and refusals are reported, not failed:
their pull requests were held to this already. Cases that break (a panic or a harness error)
fail the goldens binary itself before this runs.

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


@dataclass
class Report:
    new_refusals: list[str] = field(default_factory=list)
    new_unsound: list[str] = field(default_factory=list)
    fixed: list[str] = field(default_factory=list)
    moved: list[str] = field(default_factory=list)
    added: list[str] = field(default_factory=list)
    removed: list[str] = field(default_factory=list)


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
    """A body that was sound on main and is not now, or a case that builds now (where main
    refused it or did not have it) into a body that is not sound: the open, zero-volume
    bodies of #17716 are the second kind."""
    if not _unsound(h) or refused(h):
        return False
    if b is None or refused(b):
        return True
    return _unsound(b) is False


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
            if b is None:
                rep.added.append(name)
            elif h is None:
                rep.removed.append(name)
            elif not refused(b) and refused(h):
                rep.new_refusals.append(name)
            elif refused(b) and not refused(h):
                rep.fixed.append(name)
            else:
                rep.moved.append(name)
    return rep


def declared(body: str) -> tuple[bool, set[str]]:
    """`Results change: yes` and the cases named on `New refusal:` lines of a PR body."""
    yes = re.search(r"^\s*Results change:\s*yes\b", body, re.IGNORECASE | re.MULTILINE) is not None
    refusals = set(re.findall(r"^\s*New refusal:\s*(\S+?):?\s", body + "\n", re.MULTILINE))
    return yes, refusals


def run(base_dir: str, head_dir: str, body: str | None) -> tuple[bool, list[str]]:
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
            "FAIL: a result body is not sound where main's was, or a case now builds into a body "
            "that is not sound. No PR line waives this: fix it, or list the case as known failing "
            "with its issue."
        )
    undeclared = [n for n in rep.new_refusals if n not in named]
    section("valid input now refused (built on main)", rep.new_refusals)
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
    section("refused on main, built now", rep.fixed)
    if moves and body is not None and not yes:
        failed = True
        out.append(
            "FAIL: results moved and the PR body does not say `Results change: yes`. A change that "
            "means to move results says so on that line, with why and the pictures; one that does "
            "not (a speed-up, a refactor) must leave every result as main has it."
        )
    if not (rep.new_refusals or rep.new_unsound or moves or rep.fixed):
        out.append("every case's result is main's")
    elif body is None:
        out.append("report only (no pull request body here)")
    return failed, out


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
    a = ap.parse_args(argv)
    for d in (a.base, a.head):
        if not os.path.isdir(d):
            print(f"results_diff: no directory {d}", file=sys.stderr)
            return 2
    body = None
    if a.body:
        with open(a.body, encoding="utf-8") as f:
            body = f.read()
    failed, lines = run(a.base, a.head, body)
    text = "\n".join(lines) + "\n"
    sys.stdout.write(text)
    if a.summary:
        with open(a.summary, "a", encoding="utf-8") as f:
            f.write("### Results against main\n\n```\n" + text + "```\n")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
