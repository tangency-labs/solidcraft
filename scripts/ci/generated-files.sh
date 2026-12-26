#!/usr/bin/env bash
# Regenerates generated files on main's tip, commits them if they changed, and pushes the commit
# straight to main. Run by .github/workflows/generated.yml from a checkout of main whose origin it
# may push to. One part per run, each with its own push, so the slow one can't hold back the other:
#
#   generated-files.sh lists      THIRD-PARTY-LICENSES.txt, and the pending files folded in
#   generated-files.sh features   docs/features.md
#
# Every try starts clean from main's current tip: any rebase left in progress is aborted, main is
# fetched and the checkout is reset to it. main often moves during a run, sometimes touching the
# same catalogs or pending files. Rebasing an old regeneration onto it could conflict, and a
# conflicted rebase left in place fails every later try with "unmerged files". A push that loses a
# race just starts the next try.
#
# - lists takes seconds once xtask is built, so each try regenerates on the new tip.
# - features needs a release build of solidcraft-cli, about an hour, and main always moves in that
#   time. So the page is made once, and each try only puts that page on the new tip. Nothing else
#   writes the page, so this can't undo anybody's change; a command that landed during the build
#   comes with the next night's page.
#
# Exits 0 when the push lands or nothing changed, 1 when every try lost the race.
set -euo pipefail

part=${1:-}
tries=${GENERATED_TRIES:-3}
pause=${GENERATED_PAUSE:-10}

# What each part may change.
case "$part" in
  lists)
    paths=(THIRD-PARTY-LICENSES.txt assets/locales ATTRIBUTION.md attribution)
    message="Regenerate the licence list and fold pending files [skip ci]"
    ;;
  features)
    paths=(docs/features.md)
    message="Regenerate docs/features.md [skip ci]"
    ;;
  *)
    echo "usage: generated-files.sh lists|features" >&2
    exit 2
    ;;
esac

start_from_main() {
  if [ -d "$(git rev-parse --git-path rebase-merge)" ] || [ -d "$(git rev-parse --git-path rebase-apply)" ]; then
    git rebase --abort
  fi
  git fetch --no-tags origin +refs/heads/main:refs/remotes/origin/main
  git reset --hard origin/main
  git clean -fdq -- "${paths[@]}"
}

git config user.name "github-actions[bot]"
git config user.email "41898282+github-actions[bot]@users.noreply.github.com"

if [ "$part" = features ]; then
  start_from_main
  echo "Generating docs/features.md on main $(git rev-parse --short HEAD)"
  cargo xtask features
  page=$(mktemp)
  trap 'rm -f "$page"' EXIT
  cp docs/features.md "$page"
fi

for try in $(seq 1 "$tries"); do
  echo "::group::Try $try of $tries"
  start_from_main
  echo "On main $(git rev-parse --short HEAD)"
  if [ "$part" = features ]; then
    cp "$page" docs/features.md
  else
    cargo xtask licences     # THIRD-PARTY-LICENSES.txt
    cargo xtask fold-pending # pending locale strings and attribution rows
  fi
  if [ -z "$(git status --porcelain -- "${paths[@]}")" ]; then
    echo "unchanged"
    echo "::endgroup::"
    exit 0
  fi
  git add -A -- "${paths[@]}"
  git commit -q -m "$message"
  if git push origin HEAD:main; then
    echo "Pushed $(git rev-parse --short HEAD) onto main"
    echo "::endgroup::"
    exit 0
  fi
  echo "::endgroup::"
  echo "Try $try: main moved before the push landed; starting again from its new tip."
  if [ "$try" -lt "$tries" ]; then sleep "$pause"; fi
done
echo "::error::main kept moving: the generated files ($part) were not pushed after $tries tries."
exit 1
