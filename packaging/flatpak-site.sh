#!/usr/bin/env bash
# All Pages deployments include the book, web app, and published Flatpak repository.
# Shared by docs updates and release publication; no other workflow replaces the site.
set -euo pipefail
trap 'echo "flatpak-site.sh: line $LINENO: \"$BASH_COMMAND\" failed (exit $?)" >&2' ERR

site="${1:?site directory required}"
tag="${RELEASE_TAG:-}"
app_id=io.tangencylabs.solidcraft
# Compatibility shim (docs/compatibility.md): earlier releases used these app ids (newest first:
# 0.8 until the move to Tangency Labs, then releases before 0.8). Their refs stay in the
# repository, marked end-of-life with a rebase to $app_id once a release under $app_id has been
# imported. Until then (the latest release is still from before the move), the release's bundles
# carry an old id and are published as they are.
legacy_ids=(ai.storyteller.solidcraft)
if [ -z "$tag" ]; then
  tag="$(gh api "repos/$GITHUB_REPOSITORY/releases?per_page=100" \
    --jq '[.[] | select(.draft == false and .prerelease == false)][0].tag_name // empty')"
fi
# Before the first publication the docs and browser app can still deploy.
if [ -z "$tag" ]; then exit 0; fi
if ! printf '%s' "$tag" | grep -Eq '^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-((0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)(\.(0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*))*))?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$'; then
  echo "invalid release tag: $tag" >&2
  exit 1
fi
published="$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$tag" \
  --jq 'select(.draft == false and .published_at != null) | .tag_name')"
test "$published" = "$tag"
test -s "$site/index.html"
test -s "$site/app/index.html"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# The project's repository key (also signs the apt repository).
public_key="$here/linux/solidcraft-apt.asc"
sign_key="${FLATPAK_SIGNING_FPR:?FLATPAK_SIGNING_FPR must name the GPG key that signs the Flatpak repository}"
sign_args=(--gpg-sign="$sign_key")
if [ -n "${GNUPGHOME:-}" ]; then
  sign_args+=(--gpg-homedir="$GNUPGHOME")
fi

version="${tag#v}"
bundles="$(mktemp -d)"
gh release download "$tag" --repo "$GITHUB_REPOSITORY" --pattern SHA256SUMS.txt --dir "$bundles"
repo_dir="$site/flatpak/repo"
mkdir -p "$repo_dir"
ostree --repo="$repo_dir" init --mode=archive-z2
base_url="${PAGES_BASE_URL%/}"
# Pages reports its base URL as http:// for a custom domain; the repository is always fetched over
# HTTPS (the remote URL is stored by every client that adds it).
base_url="https://${base_url#*://}"
previous_url="$base_url/flatpak/repo"
if curl --fail --silent --location --retry 3 --retry-delay 2 --retry-connrefused --output /dev/null "$previous_url/summary"; then
  ostree --repo="$repo_dir" remote add --no-gpg-verify previous "$previous_url"
  # Transient server errors (such as intermittent HTTP 503s from the Pages host) must not fail
  # the whole deployment; retry up to 5 times (#22154).
  pulled=0
  for attempt in 1 2 3 4 5; do
    if ostree --repo="$repo_dir" pull --network-retries=5 --mirror previous; then
      pulled=1
      break
    fi
    echo "warning: ostree pull failed (attempt $attempt/5); retrying in $((attempt * 3))s..." >&2
    sleep $((attempt * 3))
  done
  ostree --repo="$repo_dir" remote delete previous
  if [ "$pulled" -eq 0 ]; then
    echo "error: failed to mirror previous repository from $previous_url after 5 attempts" >&2
    exit 1
  fi
fi
# Commits mirrored from a repository published before signing was enabled are unsigned, and
# clients refuse them. Sign each unsigned ref once; commits that already carry a signature are
# kept as they are, so a signed repository stays unchanged across deployments.
while IFS= read -r ref; do
  [ -n "$ref" ] || continue
  case "$ref" in appstream/*) continue ;; esac
  rev="$(ostree --repo="$repo_dir" rev-parse "$ref")"
  if ostree --repo="$repo_dir" show --print-detached-metadata-key=ostree.gpgsigs "$rev" >/dev/null 2>&1; then
    continue
  fi
  flatpak build-commit-from --force --no-update-summary --src-repo="$repo_dir" \
    --src-ref="$ref" "${sign_args[@]}" "$repo_dir" "$ref"
done < <(ostree --repo="$repo_dir" refs --list)
# A release can be published without a Flatpak bundle for an architecture (the release workflow
# does not hold a release back for a failed Flatpak build, such as a Flathub outage). That
# architecture keeps the build mirrored above from the previous deployment, if any, until a later
# release carries one; the docs and web app still deploy.
release_assets="$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$tag" --jq '.assets[].name')"
imported=()
for arch in x86_64 aarch64; do
  asset="solidcraft-$version-linux-$arch.flatpak"
  if ! printf '%s\n' "$release_assets" | grep -Fxq "$asset"; then
    echo "::warning title=No $arch Flatpak in $tag::$tag has no $asset; the Flatpak repository keeps its previous $arch build, if any, until a release carries one."
    continue
  fi
  gh release download "$tag" --repo "$GITHUB_REPOSITORY" --pattern "$asset" --dir "$bundles"
  (
    cd "$bundles"
    awk -v file="$asset" '$2 == file || $2 == "*" file { print; found=1 } END { exit !found }' \
      SHA256SUMS.txt | sha256sum --check -
  )
  validation_repo="$(mktemp -d)"
  ostree --repo="$validation_repo" init --mode=archive-z2
  flatpak build-import-bundle "$validation_repo" "$bundles/$asset"
  refs="$(ostree --repo="$validation_repo" refs)"
  bundle_id=
  for id in "$app_id" "${legacy_ids[@]}"; do
    if printf '%s\n' "$refs" | grep -Fxq "app/$id/$arch/stable"; then
      bundle_id=$id
      break
    fi
  done
  if [ -z "$bundle_id" ]; then
    echo "error: $asset holds none of app/{$app_id,${legacy_ids[*]}}/$arch/stable; refs:" >&2
    printf '%s\n' "$refs" >&2
    exit 1
  fi
  if [ -n "${published_id:-}" ] && [ "$published_id" != "$bundle_id" ]; then
    echo "error: $asset is $bundle_id, but the other architecture's bundle is $published_id" >&2
    exit 1
  fi
  published_id=$bundle_id
  echo "$asset: app/$bundle_id/$arch/stable"
  flatpak build-import-bundle --no-update-summary "${sign_args[@]}" "$repo_dir" "$bundles/$asset"
  imported+=("$arch")
done
if [ "${#imported[@]}" = 0 ]; then
  echo "::warning title=No Flatpak in $tag::$tag has no Flatpak bundles; the Flatpak repository keeps its previous builds."
fi
# The install instructions name the current id when no bundle of this release says otherwise.
published_id="${published_id:-$app_id}"
# `flatpak update` then offers existing installs of an old id the move to the new one, and
# Flatpak moves their ~/.var/app data folder along. The mark is a new commit on the old ref (the
# same app, so a skipped update changes nothing); it is made once and mirrored by later runs. A
# ref is marked again if its rebase points elsewhere, so every old install moves to $app_id.
for arch in x86_64 aarch64; do
  new_ref="app/$app_id/$arch/stable"
  # Only rebase to an app the repository has: a release from before the move has no new ref.
  if ! ostree --repo="$repo_dir" rev-parse "$new_ref" >/dev/null 2>&1; then
    echo "$new_ref: not in the repository yet, old ids not marked end-of-life"
    continue
  fi
  for legacy_id in "${legacy_ids[@]}"; do
    legacy_ref="app/$legacy_id/$arch/stable"
    ostree --repo="$repo_dir" rev-parse "$legacy_ref" >/dev/null 2>&1 || continue
    mark="$(ostree --repo="$repo_dir" show --print-metadata-key=ostree.endoflife-rebase "$legacy_ref" 2>/dev/null || true)"
    if [ "$mark" != "'$new_ref'" ]; then
      flatpak build-commit-from --no-update-summary --end-of-life-rebase="$legacy_id=$app_id" \
        "${sign_args[@]}" --src-ref="$legacy_ref" "$repo_dir" "$legacy_ref"
    fi
    test "$(ostree --repo="$repo_dir" show --print-metadata-key=ostree.endoflife-rebase "$legacy_ref")" = "'$new_ref'"
  done
done
flatpak build-update-repo --title="SolidCraft" --comment='Official SolidCraft releases' \
  --description='Official Flatpak repository for SolidCraft' \
  --homepage="https://github.com/$GITHUB_REPOSITORY" --default-branch=stable \
  --gpg-import="$public_key" "${sign_args[@]}" "$repo_dir"
# Flatpak clients also read the index. An empty one can abort remote-add even
# when the unindexed summary is intact.
for name in summary summary.idx summary.sig summary.idx.sig; do
  if [ ! -s "$repo_dir/$name" ]; then
    echo "error: Flatpak repository has a missing or empty $name" >&2
    exit 1
  fi
done
# Publish the binary public key both as a file and base64-encoded in GPGKey.
gpg --batch --dearmor <"$public_key" >"$site/flatpak/solidcraft.gpg"
gpg_key="$(base64 "$site/flatpak/solidcraft.gpg" | tr -d '\n')"
cat >"$site/flatpak/solidcraft.flatpakrepo" <<META
[Flatpak Repo]
Title=SolidCraft
Comment=Official SolidCraft releases
Description=Official Flatpak repository for SolidCraft
Url=$base_url/flatpak/repo/
Homepage=https://github.com/$GITHUB_REPOSITORY
GPGKey=$gpg_key
META
cat >"$site/flatpak/index.html" <<HTML
<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>SolidCraft Flatpak repository</title></head><body><main><h1>SolidCraft Flatpak repository</h1><p>Latest published release: <strong>$tag</strong></p><p><a href="solidcraft.flatpakrepo">Add the SolidCraft repository</a></p><p>Flathub provides the required Freedesktop runtime. Add both remotes to the same user installation:</p><pre>flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --if-not-exists solidcraft $base_url/flatpak/solidcraft.flatpakrepo
flatpak install --user solidcraft $published_id
flatpak run $published_id</pre></main></body></html>
HTML
touch "$site/.nojekyll"
