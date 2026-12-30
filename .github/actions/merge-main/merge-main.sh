#!/usr/bin/env bash
# Merge the pull request's head onto the current tip of its base branch (see action.yml).
# Needs BASE_REF (the base branch) and HEAD_SHA (the PR's head commit); runs in the checkout.
# BASE_SHA, when set, is the commit of the base branch to merge onto instead of its tip: a job
# that must test the same merge as an earlier job of its run (see action.yml). TRY_BASE_SHA, when set,
# is a commit to merge onto if that is possible and it is not too old; otherwise the tip is taken.
#
# The merge base must be exact. actions/checkout leaves a shallow clone, and in a shallow history
# `git merge-base` can answer with a commit at the shallow boundary instead of the real fork
# point; the merge then replays months of main and reports conflicts in files the PR never
# touched. So fetch the whole commit graph first, without blobs (they come on demand, only for
# the files the merge needs), which keeps the fetch small.
set -euo pipefail

: "${BASE_REF:?BASE_REF is not set}"
: "${HEAD_SHA:?HEAD_SHA is not set}"

fetch() {
  local deepen=()
  if [ "$(git rev-parse --is-shallow-repository)" = true ]; then
    deepen=(--unshallow)
  fi
  git fetch -q --no-tags "${deepen[@]}" --filter=blob:none origin \
    "+refs/heads/$BASE_REF:refs/remotes/origin/$BASE_REF" "$HEAD_SHA" ${BASE_SHA:+"$BASE_SHA"}
}

# Prints the conflicting files and returns non-zero when the merge conflicts.
try_merge() {
  base=${1:-${BASE_SHA:-$(git rev-parse "origin/$BASE_REF")}}
  git checkout -q --detach "$base"
  if git -c user.name=ci -c user.email=ci@localhost merge -q --no-ff --no-edit "$HEAD_SHA"; then
    return 0
  fi
  conflicts=$(git diff --name-only --diff-filter=U)
  echo "Conflicts merging $HEAD_SHA onto $BASE_REF $base:"
  printf '%s\n' "$conflicts" | sed 's/^/  /'
  git merge --abort || true
  return 1
}

# The lint levels in the root Cargo.toml of a commit. That file changes too often to compare it whole.
lints() {
  local toml
  toml=$(git show "$1:Cargo.toml") || return 1
  awk '/^\[/ { on = /^\[workspace\.lints/ } on' <<< "$toml"
}

# The packages of a commit, by their manifests.
packages() {
  git ls-tree -r --name-only "$1" -- crates apps xtask solidcore/crates | grep '/Cargo\.toml$' || true
}

# Whether to merge onto TRY_BASE_SHA; says why not. The pull request's own main commit must be in it: a
# newer one would come along with the merge and count as the pull request's change. At most 40 landings behind the tip, the first of
# them at most 6 hours old, and nothing changed since that the job itself is made of: GitHub takes the
# workflow from the PR merged onto a newer main, so its steps would call that commit's older scripts,
# and a new toolchain or lint rule would run on code without the fixes that landed with it. Nor may a
# package have come or gone: which packages to test was decided on the newer main. Any answer but "no
# difference" means the tip.
usable() {
  local tip=origin/$BASE_REF own behind first old new
  if ! [[ "$1" =~ ^[0-9a-f]{40}$ ]] || ! git merge-base --is-ancestor "$1" "$tip" 2>/dev/null; then
    echo "Not merging onto '$1': not a commit of $BASE_REF."; return 1
  fi
  if ! own=$(git merge-base "$HEAD_SHA" "$tip") || ! git merge-base --is-ancestor "$own" "$1"; then
    echo "Not merging onto $1: the pull request already has a newer $BASE_REF."; return 1
  fi
  behind=$(git rev-list --first-parent --count "$1..$tip")
  first=$(git log --first-parent --format=%ct "$1..$tip" | tail -n 1)
  if [ "$behind" -gt 40 ] || [ $(($(date +%s) - ${first:-$(date +%s)})) -gt 21600 ]; then
    echo "Not merging onto $1: $behind landings behind $BASE_REF, or more than 6 hours."; return 1
  fi
  if ! git diff --quiet "$1" "$tip" -- .github scripts/ci .cargo ':(glob)**/rust-toolchain*' ':(glob)**/clippy.toml'; then
    echo "Not merging onto $1: the CI scripts, the toolchain or the lint settings changed on $BASE_REF since."; return 1
  fi
  if ! old=$(lints "$1") || ! new=$(lints "$tip") || [ "$old" != "$new" ]; then
    echo "Not merging onto $1: the lint levels in Cargo.toml changed on $BASE_REF since."; return 1
  fi
  if [ "$(packages "$1")" != "$(packages "$tip")" ]; then
    echo "Not merging onto $1: a package was added or removed on $BASE_REF since."; return 1
  fi
}

done_with() {
  echo "Testing $(git rev-parse HEAD): PR head $HEAD_SHA merged onto $BASE_REF $base"
  if [ -n "${GITHUB_OUTPUT:-}" ]; then echo "base=$base" >> "$GITHUB_OUTPUT"; fi
}

fetch
if [ -n "${TRY_BASE_SHA:-}" ] && usable "$TRY_BASE_SHA"; then
  if try_merge "$TRY_BASE_SHA"; then done_with; exit 0; fi
  echo "Merging onto $BASE_REF's tip instead."
fi
if ! try_merge; then
  # A pinned base cannot move: its conflict is final (the earlier job merged it, so it is rare).
  if [ -n "${BASE_SHA:-}" ]; then
    echo "::error::This PR conflicts with $BASE_REF $BASE_SHA in $(printf '%s' "$conflicts" | paste -sd, - | sed 's/,/, /g')."
    exit 1
  fi
  # The base may have moved under us (a revert landing); look again once before failing.
  echo "Retrying in 30 s against a fresh $BASE_REF."
  sleep 30
  fetch
  if ! try_merge; then
    echo "::error::This PR conflicts with $BASE_REF in $(printf '%s' "$conflicts" | paste -sd, - | sed 's/,/, /g'); merge $BASE_REF into your branch."
    exit 1
  fi
fi
done_with
