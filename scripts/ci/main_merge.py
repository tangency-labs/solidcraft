#!/usr/bin/env python3
"""Did this pull request's change already pass CI, so this run need not test it again?

    python3 -I scripts/ci/main_merge.py --base BASE_SHA --head HEAD_SHA --repo OWNER/NAME \
        --pr NUMBER --head-repo OWNER/NAME --head-ref BRANCH [--run-id ID --attempt N]

Prints `carried=<url of the passing run>` when the change passed already, else `carried=`. It
passed already when any of these holds:
  - this very commit passed in another run of this pull request with the test shards (a label
    added again, approved-for-ci after a pass, a reopen, ready for review again);
  - this run's previous attempt passed with the shards ("Re-run all jobs" after a pass);
  - a commit of this pull request with the same tree (`git rev-parse HEAD^{tree}`, the same files
    exactly) passed with the shards: a rebase or a squash that changed nothing, a commit message
    reworded;
  - it is only a merge of main into a change that passed, when all of these hold:
  - HEAD is a merge commit whose second parent is on main (an ancestor of BASE): "Merge branch
    'main'", or GitHub's Update branch button;
  - the pull request's own change is the same before and after the merge (equal `git patch-id
    --verbatim`, whitespace included), or the merge is exactly the one git makes by itself (`git
    merge-tree` of its two parents, without a conflict, gives HEAD's tree: main changed lines near
    the change's own). Either way nobody resolved a conflict or added anything in the merge.
    Or, for a change to the app only, its own lines are the same: per file the same added and
    removed lines in the same order, each block in the same function or item and under or over the same
    attribute (see own_lines); and
    HEAD is git's own merge everywhere but inside the conflicts git left (see only_in_conflicts),
    so that a person can have worked nowhere else. What no rule can tell is the order in which main's
    lines and the change's meet inside one conflict: the quick compile and the merge batch's tests
    cover that. That one also prints `joined=<the change>`: such a head
    still gets the quick compile;
  - a ci.yml run of this pull request (by number, or for a fork, where GitHub lists no pull
    request on the run, by head repository and branch) for the change before the merge passed
    with the test shards. When that change was
    itself only a merge of main (a run that carried, its shards skipped), the walk goes on down
    the first parents, through at most MAX_CHAIN merges, to the run where the shards ran.

A passing run counts only while the main it was tested with (the base GitHub merged the head into)
is at most MAX_MAIN_AGE old. The run's own start says too little: GitHub may have merged the head
into an older main. What landed since was never tested with this change.

Then the run needs only the repository checks: the change was tested, and main tests the merged
result after it lands. Any doubt (an error, an API failure, an unexpected shape) prints
`carried=` and nothing is carried.

With --full-ci (the label full-ci was added) a pass of another commit counts only where the merge
tooling can see it too: not for another commit with the same tree, and not for a merge of main on
which Clippy passed by itself, whose skipped tests then read as tests still due; that one also
prints `again=<url>`, the pass not used. Reads GH_TOKEN from the environment for the API.
"""
import argparse
import datetime
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request

API = "https://api.github.com"
SHARD_PREFIX = "Native Linux tests"
# The pull request's lint job, by its whole name: "Native Linux Clippy (queue and main)" is listed too, skipped.
LINT_JOB = "Native Linux Clippy"
# The job whose checkout says which main the run tested, and the line in its log.
CHECKOUT_JOB = "Select checks"
MERGED_INTO = re.compile(r"^\S+ HEAD is now at [0-9a-f]+ Merge ([0-9a-f]{40}) into ([0-9a-f]{40})\s*$", re.M)
MAX_MAIN_AGE = 72 * 3600
# Consecutive merges of main followed back to a run whose shards ran.
MAX_CHAIN = 10


def git(*args):
    return subprocess.run(["git", *args], capture_output=True, text=True, check=True).stdout


def patch_id(a, b):
    """The stable patch id of `git diff a b` ("" for an empty diff)."""
    diff = subprocess.run(["git", "diff", "--no-renames", a, b], capture_output=True, check=True).stdout
    if not diff.strip():
        return ""
    # --verbatim: --stable ignores whitespace, which matters in strings and indentation.
    out = subprocess.run(["git", "patch-id", "--verbatim"], input=diff, capture_output=True, check=True).stdout
    return out.split()[0].decode() if out.split() else ""


def automatic_merge(change, merged, head):
    """Whether HEAD is exactly git's own merge of its two parents: no conflict, nothing added."""
    p = subprocess.run(["git", "merge-tree", "--write-tree", "--no-messages", change, merged], capture_output=True, text=True)
    return p.returncode == 0 and p.stdout.split("\n")[0].strip() == git("rev-parse", f"{head}^{{tree}}").strip()


# A change that touches any of these carries only with an equal patch id: the kernel, the dependencies, what gets
# built, CI itself.
STRICT = re.compile(r"^(solidcore|crates/(kernel[^/]*|smlib)|vendor|scripts|xtask|\.github|\.cargo|\.config)/|(^|/)(Cargo\.(lock|toml)|build\.rs)$|^rust-toolchain")
# git's own function patterns for the languages it knows; without them a method's heading is only its `impl`.
ATTRIBUTES = "*.rs diff=rust\n*.py diff=python\n"
ITEM = re.compile(r"((pub(\([^)]*\))?|async|const|unsafe|default|extern( \"[^\"]*\")?)\s+)*(fn|impl|mod|trait|struct|enum|union|class|def)\b|macro_rules!")
MAX_FILES = 300
# More separate edits than this in one file are not compared: `enclosing` walks up the file for each.
MAX_BLOCKS = 500
# What `git merge-tree` writes into a file where the two sides clash.
CONFLICT = re.compile(r"^<<<<<<< .*?^>>>>>>> [^\n]*\n?", re.S | re.M)
MARKER = re.compile(r"^(<<<<<<<|>>>>>>>)", re.M)
# A comment behind the code of a line.
BEHIND = re.compile(r"\s+(//.*|/\*.*\*/|#\s.*)$")


def enclosing(lines, at, first):
    """The headings of the functions and items around line number `at` (0-based), innermost first, by their indentation, each down
    to its `{`. git's heading names only the nearest one: `fn new` may be in another `impl` of the file. Raises ValueError when the
    outermost line is no heading: a comment or the text of a string at the margin hides the item around it."""
    indent = len(first) - len(first.lstrip())
    out = []
    for number in range(at - 1, -1, -1):
        if indent == 0:
            break
        line, text = lines[number], lines[number].lstrip()
        # The rest of a heading over several lines stands as far left as its first one.
        if not text.strip() or text[0] in ")]}>{" or re.match(r"where\b", text):
            continue
        if len(line) - len(text) < indent:
            indent = len(line) - len(text)
            if ITEM.match(text):
                end = next((i for i in range(number, at) if BEHIND.sub("", lines[i].rstrip()).endswith(("{", ";", ":", "}"))), number)
                out.append("\n".join(lines[number:end + 1]))
            elif indent == 0:
                raise ValueError(f"no function or item: {text[:60]!r}")
    return out


# The last line of an attribute or a decorator: it belongs to the code under it. A `)` or `]` alone may end one of several lines.
ATTRIBUTE = re.compile(r"#!?\[|@|.*\)\]$|[)\]]$")
COMMENT = re.compile(r"$|//|/\*|\*( |/|$)|#(?!!?\[)")


def attribute_above(lines, at):
    """The attribute that ends right above line number `at`, over blank lines and comments, or None."""
    text = next((t for t in (line.strip() for line in reversed(lines[:at])) if not COMMENT.match(t)), "")
    # Both ways: what looks like a comment behind it may stand in a string.
    return text if ATTRIBUTE.match(text) or ATTRIBUTE.match(BEHIND.sub("", text)) else None


def code_below(lines, at):
    """The first line from number `at` on that is no attribute, comment or blank line: what an attribute above `at` belongs to."""
    depth = 0
    for text in (line.strip() for line in lines[at:]):
        if COMMENT.match(text):
            continue
        if depth <= 0 and not re.match(r"#!?\[|@", text):
            return text
        bare = BEHIND.sub("", re.sub(r'"[^"]*"', "", text))
        depth += sum(bare.count(c) for c in "([{") - sum(bare.count(c) for c in ")]}")
    return None


def own_lines(a, b, attributes):
    """What `git diff a b` adds and removes, without main's lines beside it: {path: (modes, status, blobs of a binary file, blocks)}. A block is a run of
    removed and added lines with git's heading for it (the function or item), the items around that, the attribute right
    above it and, when it ends with an attribute itself, the code that one belongs to. None when the
    change is not one to the app alone."""
    def run(*args):
        out = subprocess.run(["git", "-c", f"core.attributesFile={attributes}", *args], capture_output=True, check=True).stdout
        return out.decode("utf-8", "surrogateescape")

    raw = run("diff", "--raw", "-z", "--no-abbrev", "--no-renames", a, b).split("\0")
    entries = list(zip(raw[0::2], raw[1::2]))
    if len(entries) > MAX_FILES or any(STRICT.search(path) for _, path in entries):
        return None
    files = {}
    for info, path in entries:
        old_mode, new_mode, old_blob, new_blob, status = info.lstrip(":").split(" ")
        patch = run("diff", "--no-renames", "--no-color", "--no-ext-diff", "--no-textconv", "-U0", a, b, "--", f":(literal){path}").split("\n")
        starts = [i for i, line in enumerate(patch) if line.startswith("@@ ")]
        if len(starts) > MAX_BLOCKS:
            return None
        # No text to compare: the very same file before and after.
        whole = (old_blob, new_blob) if any(line.startswith("Binary files ") for line in patch[:starts[0] if starts else None]) else ()
        sides = {"-": run("show", f"{a}:{path}").split("\n") if starts and status != "A" else [],
                 "+": run("show", f"{b}:{path}").split("\n") if starts and status != "D" else []}
        blocks = []
        for start, end in zip(starts, [*starts[1:], len(patch)]):
            m = re.match(r"@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@ ?(.*)", patch[start], re.S)
            body = [line for line in patch[start + 1:end] if line]
            around = []
            for sign, number in (("-", m[1]), ("+", m[2])):
                first = next((line[1:] for line in body if line[0] == sign and line[1:].strip()), None)
                if first is not None:
                    top, own = int(number) - 1, [line[1:] for line in body if line[0] == sign]
                    ends = attribute_above(own, len(own))
                    around.append((sign, enclosing(sides[sign], top, first), attribute_above(sides[sign], top),
                                   ends and code_below(sides[sign], top + len(own))))
            # `mod x;` above the block is a neighbour, not where the block is.
            blocks.append(("" if m[3].endswith(";") else m[3], around, body))
        files[path] = (old_mode, new_mode, status, whole, blocks)
    return files


def only_in_conflicts(change, merged, head):
    """Whether HEAD is git's own merge of its two parents everywhere but inside the conflicts git left. Without this a line of
    the change could move within its function, or leave an attribute of main without its test."""
    def run(*args, codes=(0,)):
        p = subprocess.run(["git", *args], capture_output=True)
        if p.returncode not in codes:
            raise subprocess.CalledProcessError(p.returncode, p.args)
        return p.stdout.decode("utf-8", "surrogateescape")

    tree, *clashed = run("merge-tree", "--write-tree", "--no-messages", "--name-only", "-z", change, merged, codes=(0, 1)).split("\0")[:-1]
    for path in run("diff-tree", "-r", "-z", "--name-only", "--no-renames", tree, head).split("\0")[:-1]:
        # git made this file by itself, or the text of a marker stands in the file: where a person worked can't be told.
        if path not in clashed or any(MARKER.search(run("show", f"{side}:{path}")) for side in (change, merged)):
            return False
        # A file that only one of them has raises: nothing is carried.
        automatic, joined = run("show", f"{tree}:{path}"), run("show", f"{head}:{path}")
        kept = CONFLICT.split(automatic)
        if len(kept) < 2 or not joined.startswith(kept[0]) or not joined.endswith(kept[-1]):
            return False
        at, end = len(kept[0]), len(joined) - len(kept[-1])
        if at > end:
            return False
        for text in kept[1:-1]:
            found = joined.find(text, at, end)
            if found < 0:
                return False
            at = found + len(text)
    return True


def same_own_lines(fork_point, change, merged, head):
    """Whether the change's own lines are the same before (fork_point..change) and after the merge (merged..head), and nothing
    outside the conflicts of the merge was touched."""
    try:
        with tempfile.NamedTemporaryFile("w", suffix=".gitattributes") as f:
            f.write(ATTRIBUTES)
            f.flush()
            before = own_lines(fork_point, change, f.name)
            return bool(before) and before == own_lines(merged, head, f.name) and only_in_conflicts(change, merged, head)
    except (subprocess.CalledProcessError, OSError, ValueError, TypeError, IndexError) as e:
        print(f"own lines not compared ({e})", file=sys.stderr)
        return False


def merge_of_main(base, head):
    """The first parent of HEAD when HEAD only merges main into an unchanged change, else None."""
    return merge_kind(base, head)[0]


def merge_kind(base, head):
    """(merge_of_main, whether only the change's own lines are the same, not the lines of main beside them)."""
    parents = git("rev-list", "--parents", "-n", "1", head).split()[1:]
    if len(parents) != 2:
        return None, False
    change, merged = parents
    if subprocess.run(["git", "merge-base", "--is-ancestor", merged, base]).returncode != 0:
        return None, False
    fork_point = git("merge-base", change, merged).strip()
    before, after = patch_id(fork_point, change), patch_id(merged, head)
    if not before:
        return None, False
    if before == after or automatic_merge(change, merged, head):
        return change, False
    return (change, True) if same_own_lines(fork_point, change, merged, head) else (None, False)


def merge_chain(base, head):
    """The changes HEAD carries from, nearest first: the first parent of each consecutive merge of
    main that added nothing of its own (see merge_of_main)."""
    chain, cur = [], head
    for _ in range(MAX_CHAIN):
        change = merge_of_main(base, cur)
        if change is None:
            break
        chain.append(change)
        cur = change
    return chain


def get(url, token):
    req = urllib.request.Request(url, headers={"Accept": "application/vnd.github+json", "Authorization": f"Bearer {token}"})
    with urllib.request.urlopen(req, timeout=20) as r:
        return json.load(r)


def get_text(url, token):
    """A job's log. GitHub redirects to a storage host, which must not get the token."""
    req = urllib.request.Request(url, headers={"Accept": "application/vnd.github+json"})
    req.add_unredirected_header("Authorization", f"Bearer {token}")
    with urllib.request.urlopen(req, timeout=20) as r:
        return r.read().decode("utf-8", "replace")


def landed_at(repo, sha, token):
    """When commit `sha` of main was made, in seconds: from the local clone, or the API."""
    try:
        return int(git("show", "-s", "--format=%ct", sha))
    except subprocess.CalledProcessError:
        date = get(f"{API}/repos/{repo}/commits/{sha}", token)["commit"]["committer"]["date"]
        return int(datetime.datetime.fromisoformat(date).timestamp())


def recent_main(repo, run, jobs, token):
    """Whether the main this run tested its head with is at most MAX_MAIN_AGE old. Not when the log doesn't say which main it was."""
    job = next((j for j in jobs if j.get("name") == CHECKOUT_JOB), None)
    said = MERGED_INTO.search(get_text(f"{API}/repos/{repo}/actions/jobs/{job['id']}/logs", token)) if job else None
    if not said or said[1] != run.get("head_sha"):
        print(f"{run.get('html_url', '')} passed, but its log doesn't say with which main: not counted", file=sys.stderr)
        return False
    age = time.time() - landed_at(repo, said[2], token)
    if age > MAX_MAIN_AGE:
        print(f"{run.get('html_url', '')} passed, but with main {said[2]}, {age / 3600:.0f} hours old: not counted", file=sys.stderr)
        return False
    return True


def same_pull_request(run, pr, head_repo, head_ref):
    """Whether a workflow run belongs to this pull request, not another one with the same head."""
    numbers = [p.get("number") for p in run.get("pull_requests") or []]
    if numbers:
        return pr in numbers
    return (run.get("head_repository") or {}).get("full_name") == head_repo and run.get("head_branch") == head_ref


def passing_run(repo, sha, token, pr, head_repo, head_ref, job="", status="&status=success"):
    """URL of a successful ci.yml run of this pull request at `sha` whose test shards (or the job named `job`) all passed.
    With status="" the run itself need not have passed. The tests count only with a recent main (recent_main)."""
    runs = get(f"{API}/repos/{repo}/actions/workflows/ci.yml/runs?head_sha={sha}&event=pull_request{status}&per_page=10", token)
    for run in runs.get("workflow_runs", []):
        if not same_pull_request(run, pr, head_repo, head_ref):
            continue
        jobs = get(f"{API}/repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100", token).get("jobs", [])
        shards = [j for j in jobs if (j.get("name", "") == job if job else j.get("name", "").startswith(SHARD_PREFIX))]
        if shards and all(j.get("conclusion") == "success" for j in shards) and (job or recent_main(repo, run, jobs, token)):
            return run.get("html_url", "")
    return ""


def previous_attempt(repo, run_id, attempt, token):
    """URL of this run's previous attempt when it passed with the test shards, else ""."""
    if attempt < 2:
        return ""
    prev = get(f"{API}/repos/{repo}/actions/runs/{run_id}/attempts/{attempt - 1}", token)
    if prev.get("conclusion") != "success":
        return ""
    jobs = get(f"{API}/repos/{repo}/actions/runs/{run_id}/attempts/{attempt - 1}/jobs?per_page=100", token).get("jobs", [])
    shards = [j for j in jobs if j.get("name", "").startswith(SHARD_PREFIX)]
    if shards and all(j.get("conclusion") == "success" for j in shards) and recent_main(repo, prev, jobs, token):
        return prev.get("html_url", "")
    return ""


def tree_of(repo, sha, token):
    """The tree of `sha`: from the local clone, or the API for a commit the clone lacks
    (a force-pushed one)."""
    try:
        return git("rev-parse", f"{sha}^{{tree}}").strip()
    except subprocess.CalledProcessError:
        return get(f"{API}/repos/{repo}/commits/{sha}", token).get("commit", {}).get("tree", {}).get("sha", "")


# Earlier heads of the pull request looked at for the same tree (each may cost an API call or two).
MAX_TREES = 5


def same_tree_run(repo, head, token, pr, head_repo, head_ref):
    """URL of a passing run of an earlier head of this pull request with HEAD's exact tree."""
    tree = git("rev-parse", f"{head}^{{tree}}").strip()
    runs = get(f"{API}/repos/{repo}/actions/workflows/ci.yml/runs?branch={urllib.parse.quote(head_ref, safe='')}&event=pull_request&status=success&per_page=30", token)
    seen = set()
    for run in runs.get("workflow_runs", []):
        sha = run.get("head_sha", "")
        if sha == head or sha in seen or not same_pull_request(run, pr, head_repo, head_ref):
            continue
        seen.add(sha)
        if len(seen) > MAX_TREES:
            break
        if tree_of(repo, sha, token) == tree:
            url = passing_run(repo, sha, token, pr, head_repo, head_ref)
            if url:
                return sha, url
    return "", ""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", required=True)
    ap.add_argument("--head", required=True)
    ap.add_argument("--repo", required=True)
    ap.add_argument("--pr", required=True, type=int)
    ap.add_argument("--head-repo", required=True)
    ap.add_argument("--head-ref", required=True)
    ap.add_argument("--run-id", default="")
    ap.add_argument("--attempt", type=int, default=1)
    ap.add_argument("--full-ci", action="store_true")
    a = ap.parse_args()
    carried = joined = ""
    try:
        token = os.environ.get("GH_TOKEN", "")
        if token and a.run_id:
            carried = previous_attempt(a.repo, a.run_id, a.attempt, token)
            if carried:
                print(f"attempt {a.attempt - 1} of this run passed: {carried}", file=sys.stderr)
        if token and not carried:
            carried = passing_run(a.repo, a.head, token, a.pr, a.head_repo, a.head_ref)
            if carried:
                print(f"{a.head} already passed: {carried}", file=sys.stderr)
        if token and not carried and not a.full_ci:
            sha, carried = same_tree_run(a.repo, a.head, token, a.pr, a.head_repo, a.head_ref)
            if carried:
                print(f"{a.head} has the tree of {sha}, which passed: {carried}", file=sys.stderr)
        above = a.head
        for change in merge_chain(a.base, a.head) if token and not carried else []:
            if merge_kind(a.base, above)[1]:
                joined = change
            above = change
            carried = passing_run(a.repo, change, token, a.pr, a.head_repo, a.head_ref)
            if carried:
                print(f"{a.head} merges main into {change}, which passed: {carried}", file=sys.stderr)
                if a.full_ci and passing_run(a.repo, a.head, token, a.pr, a.head_repo, a.head_ref, LINT_JOB, ""):
                    print(f"again={carried}")
                    carried = ""
                break
        if joined and carried:
            print(f"joined={joined}")
            print(f"only the change's own lines are the same as in {joined}: main changed lines beside them", file=sys.stderr)
    except (subprocess.CalledProcessError, OSError, ValueError, KeyError) as e:
        print(f"not carried ({e})", file=sys.stderr)
        carried = ""
    print(f"carried={carried}")


if __name__ == "__main__":
    main()
