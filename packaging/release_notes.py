#!/usr/bin/env python3
"""Generate the part of a new release's notes that follows the hand-written introduction."""
import json
import os
import subprocess
import sys


def sort_changes(body):
    """Sort each run of PR bullets within What's Changed, leaving other sections alone."""
    lines = body.split("\n")
    in_changes = False
    start = None
    # A final separator also flushes a list with no trailing newline.
    for i, line in enumerate(lines + [""]):
        if line.startswith("## "):
            in_changes = line.rstrip() == "## What's Changed"
        if in_changes and line.startswith("* "):
            if start is None:
                start = i
        elif start is not None:
            lines[start:i] = sorted(lines[start:i], key=title)
            start = None
    return "\n".join(lines)


def title(entry):
    # Equal titles keep GitHub's order, regardless of the contributor or PR number.
    return entry.rsplit(" by @", 1)[0].casefold()


def generate(tag, repo, sha):
    # Start at the newest published release, including pre-releases. Starting at the
    # latest stable release can put the body over GitHub's 125,000 character limit.
    previous = subprocess.check_output([
        "gh", "release", "list", "--repo", repo, "--exclude-drafts", "--limit", "30",
        "--json", "tagName,publishedAt", "--jq", "sort_by(.publishedAt) | last | .tagName // empty",
    ], text=True).strip()
    args = ["gh", "api", f"repos/{repo}/releases/generate-notes", "-f", f"tag_name={tag}",
            "-f", f"target_commitish={sha}"]
    if previous:
        args.extend(["-f", f"previous_tag_name={previous}"])
    return sort_changes(json.loads(subprocess.check_output(args))["body"])


if __name__ == "__main__":
    print("\n" + generate(sys.argv[1], os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_SHA"]))
