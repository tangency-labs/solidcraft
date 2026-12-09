#!/usr/bin/env bash
# Release step: fold the pending kernel result changes into the BASE table.
#
# Every file in crates/kernel/src/result_versions/pending/ raises its family's number by one
# (crates/kernel/build.rs). This adds each family's count to its BASE number in
# crates/kernel/src/result_versions.rs and deletes the files, so every number stays what development
# builds have been writing. Run by scripts/fold-format-pending.sh; commit the result with the
# release's version bump. Nothing to do when nothing is pending.
# See crates/kernel/src/result_versions/pending/README.md.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
table="$root/crates/kernel/src/result_versions.rs"
dir="$root/crates/kernel/src/result_versions/pending"

shopt -s nullglob
pending=("$dir"/*.txt)
if [ ${#pending[@]} -eq 0 ]; then
  echo "No pending kernel result changes: every family keeps its number."
  exit 0
fi

counts=""
for f in "${pending[@]}"; do
  family=$(grep -m1 -v '^[[:space:]]*$' "$f" | cut -d: -f1 | tr -d '[:space:]')
  [ -n "$family" ] || { echo "${f##*/}: no family (write one line, '<family>: <why>')" >&2; exit 1; }
  counts="$counts $family"
done
counts=$(tr ' ' '\n' <<< "$counts" | sed '/^$/d' | sort | uniq -c | awk '{print $2 "=" $1}' | tr '\n' ' ')

tmp=$(mktemp)
trap 'rm -f "$tmp"' EXIT
awk -v counts="$counts" '
  BEGIN { n = split(counts, a, " "); for (i = 1; i <= n; i++) { split(a[i], kv, "="); c[kv[1]] = kv[2] } }
  /const BASE/ { inbase = 1 }
  inbase {
    line = $0; out = ""
    while (match(line, /\(Family::[A-Za-z]+, [0-9]+\)/)) {
      tok = substr(line, RSTART, RLENGTH)
      name = tok; sub(/^\(Family::/, "", name); sub(/,.*/, "", name)
      num = tok; sub(/.*, /, "", num); sub(/\)/, "", num)
      fam = tolower(name)
      if (fam in c) { printf "%s: %d -> %d\n", fam, num, num + c[fam] > "/dev/stderr"; num += c[fam]; done[fam] = 1 }
      out = out substr(line, 1, RSTART - 1) "(Family::" name ", " num ")"
      line = substr(line, RSTART + RLENGTH)
    }
    $0 = out line
    if ($0 ~ /\];/) inbase = 0
  }
  { print }
  END { for (f in c) if (!(f in done)) { printf "pending changes name %s, which is not in BASE\n", f > "/dev/stderr"; bad = 1 } exit bad }
' "$table" > "$tmp"
cat "$tmp" > "$table"
git -C "$root" rm -q -f -- "${pending[@]}"
echo "Folded ${#pending[@]} kernel result change(s) into BASE:"
for f in "${pending[@]}"; do echo "  ${f##*/}"; done
echo "Commit crates/kernel/src/ with the version bump."
