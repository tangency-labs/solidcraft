#!/usr/bin/env bash
# Checks the kernel's pending result changes (crates/kernel/src/result_versions/pending/): every
# file names a family of the BASE table, two branches that each raise one family merge without a
# conflict, and the release fold adds each family's count to its BASE number and deletes the files.
# The build refuses a bad file too (crates/kernel/build.rs); this finds it without building.
set -euo pipefail

root=$(git rev-parse --show-toplevel)
table="$root/crates/kernel/src/result_versions.rs"
families=$(sed -n '/const BASE/,/\];/p' "$table" | grep -o '(Family::[A-Za-z]*' | sed 's/(Family:://' | tr '[:upper:]' '[:lower:]')
[ -n "$families" ] || { echo "FAIL: no families in BASE ($table)" >&2; exit 1; }

# Every pending file in this tree: <family>-<slug>.txt holding one line, '<family>: <why>'.
shopt -s nullglob
bad=0
for f in "$root"/crates/kernel/src/result_versions/pending/*; do
  name=${f##*/}
  [ "$name" = README.md ] && continue
  case $name in *.txt) ;; *) echo "FAIL: $name: a pending result change is a .txt file" >&2; bad=1; continue ;; esac
  lines=$(grep -c -v '^[[:space:]]*$' "$f" || true)
  line=$(grep -m1 -v '^[[:space:]]*$' "$f" || true)
  family=$(cut -d: -f1 <<< "$line" | tr -d '[:space:]')
  why=$(cut -s -d: -f2- <<< "$line" | tr -d '[:space:]')
  if [ "$lines" != 1 ] || [ -z "$why" ]; then
    echo "FAIL: $name: write one line, '<family>: <why>'" >&2; bad=1
  elif ! grep -qx "$family" <<< "$families"; then
    echo "FAIL: $name: '$family' is not a family; the families are $(tr '\n' ' ' <<< "$families")" >&2; bad=1
  elif [[ $name != "$family"-* ]]; then
    echo "FAIL: $name: start the file name with its family, '$family-'" >&2; bad=1
  fi
done
[ "$bad" -eq 0 ] || exit 1

tmp=$(mktemp -d)
cleanup() {
  local status=$?
  trap - EXIT
  set +e
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    rm -rf "$tmp" 2>/dev/null && [ ! -e "$tmp" ] && break
    sleep 0.2
  done
  exit "$status"
}
trap cleanup EXIT
repo="$tmp/repo"
mkdir -p "$repo/crates/kernel/src/result_versions/pending" "$repo/scripts"
cp "$table" "$repo/crates/kernel/src/"
cp "$root/scripts/fold-result-versions-pending.sh" "$repo/scripts/"
git() { command git -C "$repo" -c user.name=test -c user.email=test@example.com -c gc.auto=0 -c maintenance.auto=false -c gc.autoDetach=false -c core.fsmonitor=false "$@"; }
git init -q -b main
git add -A
git commit -qm base

number() { sed -n '/const BASE/,/\];/p' "$repo/crates/kernel/src/result_versions.rs" | grep -o "(Family::$1, [0-9]*)" | grep -o '[0-9]*'; }
boolean=$(number Boolean)
blend=$(number Blend)
make=$(number Make)

change() {
  git switch -q -c "$1" main
  mkdir -p "$repo/crates/kernel/src/result_versions/pending"
  printf '%s: %s\n' "$2" "$1" > "$repo/crates/kernel/src/result_versions/pending/$1.txt"
  git add -A
  git commit -qm "$1"
}
change boolean-second boolean
change boolean-first boolean
change blend-third blend

git switch -q main
if ! git merge-tree --write-tree boolean-first boolean-second > /dev/null; then
  echo "FAIL: two pending result changes to one family conflict" >&2
  exit 1
fi
git merge -q --no-edit boolean-first boolean-second blend-third > /dev/null
(cd "$repo" && bash scripts/fold-result-versions-pending.sh) > "$tmp/fold.log" 2>&1 || { cat "$tmp/fold.log" >&2; echo "FAIL: the fold failed" >&2; exit 1; }
[ "$(number Boolean)" = $((boolean + 2)) ] || { echo "FAIL: boolean folded to $(number Boolean), expected $((boolean + 2))" >&2; exit 1; }
[ "$(number Blend)" = $((blend + 1)) ] || { echo "FAIL: blend folded to $(number Blend), expected $((blend + 1))" >&2; exit 1; }
[ "$(number Make)" = "$make" ] || { echo "FAIL: make changed to $(number Make) with nothing pending" >&2; exit 1; }
[ -z "$(ls "$repo/crates/kernel/src/result_versions/pending/" 2>/dev/null)" ] || { echo "FAIL: pending changes left after the fold" >&2; exit 1; }
second=$(cd "$repo" && bash scripts/fold-result-versions-pending.sh 2>&1)
grep -q "No pending kernel result changes" <<< "$second" || { echo "FAIL: a second fold did something: $second" >&2; exit 1; }
[ "$(number Boolean)" = $((boolean + 2)) ] || { echo "FAIL: a second fold changed boolean" >&2; exit 1; }
echo "ok: pending result changes name real families, merge cleanly and fold into BASE (boolean $boolean -> $((boolean + 2)), blend $blend -> $((blend + 1)))"
