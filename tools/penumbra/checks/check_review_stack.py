"""Audit captured draft metadata against the documented review dependency graph."""
import argparse
import json
import re
from pathlib import Path

PREFIX = "penumbra/review/"
ROW = re.compile(
    r"^\| \[#([0-9]+)\]\(https://github\.com/tangency-labs/solidcraft/pull/([0-9]+)\)"
    r" \| `([a-z0-9-]+)` → `([a-z0-9-]+)` \| `([0-9a-f]{10,40})` "
    r"\| ([1-9][0-9]*) \| [^|]+ \|$"
)
OID = re.compile("[0-9a-f]{40}")


def audit(document, captures):
    branches = {"main"}
    seen = set()
    commits = set()
    statuses = {}
    for line in document.splitlines():
        if not line.startswith("| [#"):
            continue
        row = ROW.fullmatch(line)
        if not row:
            raise ValueError(f"malformed stack row: {line!r}")
        label, link_number, base, head, pinned, _ = row.groups()
        number = int(label)
        if label != link_number or number in seen or head in branches or base not in branches:
            raise ValueError(f"invalid link, duplicate branch or unordered parent: #{number}")
        entry = captures.get(number)
        if not (
            isinstance(entry, dict)
            and type(entry.get("number")) is int and entry["number"] == number
            and entry.get("baseRefName") == (base if base == "main" else PREFIX + base)
            and entry.get("headRefName") == PREFIX + head
            and entry.get("state") == "OPEN" and entry.get("isDraft") is True
        ):
            raise ValueError(f"unmatched, retargeted or non-draft capture: #{number}")
        oid = entry.get("headRefOid")
        if not isinstance(oid, str) or not OID.fullmatch(oid) or not oid.startswith(pinned) or oid in commits:
            raise ValueError(f"changed, invalid or duplicate head: #{number}")
        merge_state = entry.get("mergeStateStatus")
        if not isinstance(merge_state, str) or not merge_state:
            raise ValueError(f"missing merge state: #{number}")
        commits.add(oid)
        seen.add(number)
        branches.add(head)
        statuses[number] = merge_state
    if not seen or seen != set(captures):
        raise ValueError("review table and captured PR inventory differ")
    return {"draft_heads_verified": len(seen), "merge_mechanics_only": statuses,
            "ci_verified": False, "enqueue_authorized": False}


def unique_record(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key {key!r}")
        result[key] = value
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("document", type=Path)
    parser.add_argument("captures", type=Path, nargs="+")
    args = parser.parse_args()
    snapshots = {}
    for path in args.captures:
        number = int(path.stem)
        if number in snapshots:
            parser.error(f"duplicate capture for #{number}")
        snapshots[number] = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_record)
    print(json.dumps(audit(args.document.read_text(encoding="utf-8"), snapshots), indent=2))


if __name__ == "__main__":
    main()
