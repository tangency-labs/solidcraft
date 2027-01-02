#!/usr/bin/env bash
# Regenerates the generated files on main's tip, commits them if they changed, and pushes the
# commit straight to main. Run by .github/workflows/generated.yml, which is started by hand, from a
# checkout of main whose origin it may push to.
#
# Every try starts clean from main's current tip: any rebase left in progress is aborted, main is
# fetched and the checkout is reset to it. main usually moves during a run, sometimes touching the
# same catalogs or pending files. Rebasing an old regeneration onto it can then conflict, and a
# conflicted rebase left in place fails every later try with "unmerged files". A push that loses
# the race just starts the next try.
#
# A lost push does not repeat the whole job. docs/features.md needs a release build of
# solidcraft-cli, about an hour, and main always moves in that time: so the page is made once, and
# each try only puts that page on the new tip. Nothing else writes the page, so this can't undo
# anybody's change; a command that landed during the build comes with the next run's page. The
# licence list and the pending files take seconds once xtask is built and must match the tip they
# land on (its Cargo.lock, its catalogs), so each try makes those again.
#
# Exits 0 when the push lands or nothing changed, 1 when every try lost the race.
set -euo pipefail

# What the job may change: the generated files and the pending files folded into them.
paths=(THIRD-PARTY-LICENSES.txt docs/features.md assets/locales ATTRIBUTION.md attribution)
tries=${GENERATED_TRIES:-3}
pause=${GENERATED_PAUSE:-10}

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

start_from_main
echo "Generating docs/features.md on main $(git rev-parse --short HEAD)"
cargo xtask features
page=$(mktemp)
trap 'rm -f "$page"' EXIT
cp docs/features.md "$page"

for try in $(seq 1 "$tries"); do
  echo "::group::Try $try of $tries"
  start_from_main
  echo "On main $(git rev-parse --short HEAD)"
  cp "$page" docs/features.md
  cargo xtask licences     # THIRD-PARTY-LICENSES.txt
  cargo xtask fold-pending # pending locale strings and attribution rows
  if [ -z "$(git status --porcelain -- "${paths[@]}")" ]; then
    echo "unchanged"
    echo "::endgroup::"
    exit 0
  fi
  git add -A -- "${paths[@]}"
  git commit -q -m "Regenerate generated files and fold pending files [skip ci]"
  if git push origin HEAD:main; then
    echo "Pushed $(git rev-parse --short HEAD) onto main"
    echo "::endgroup::"
    exit 0
  fi
  echo "::endgroup::"
  echo "Try $try: main moved before the push landed; starting again from its new tip."
  [ "$try" -lt "$tries" ] && sleep "$pause"
done
echo "::error::main kept moving: the generated files were not pushed after $tries tries."
exit 1
