#!/usr/bin/env bash
# Adds a release's .deb packages to the apt repository at https://apt.solidcraft.io and signs it.
# Run by .github/workflows/apt.yml; runs the same way by hand for a backfill or a test suite.
#
#   packaging/linux/apt-repo.sh <repo-dir> <suite> <tag> <deb>...
#
# <repo-dir> is a checkout of the `apt-repository` branch (apt.yml commits it), holding
# dists/<suite>/main/binary-<arch>/Packages (missing files mean an empty suite). The script adds a
# stanza for each .deb to its architecture's Packages, replacing a stanza with the same file
# name, so every earlier version stays listed and installable. It then writes Packages.gz, the
# by-hash copies, Release, Release.gpg and InRelease.
#
# The .debs themselves are not stored: a stanza's Filename is pool/<tag>/<asset name>, and
# apt.solidcraft.io (packaging/linux/apt-worker.js) redirects /pool/<tag>/<file> to the GitHub
# release asset releases/download/<tag>/<file>. apt checks each download against the size and
# hash in the signed index, so the redirect needs no trust.
#
# Signing uses the default secret key of $GNUPGHOME, or $APT_SIGNING_FPR when set; the passphrase
# comes from the file $APT_SIGNING_PASSPHRASE_FILE when set.
#
# Needs: apt-ftparchive (apt-utils), dpkg-deb, gpg, gzip, sha256sum.
set -euo pipefail

if [ $# -lt 4 ]; then
  echo "usage: $0 <repo-dir> <suite> <tag> <deb>..." >&2
  exit 2
fi
REPO="$(cd "$1" && pwd)"
SUITE="$2"
TAG="$3"
shift 3

case "$SUITE" in *[!a-z0-9-]* | '') echo "error: bad suite name: $SUITE" >&2; exit 2 ;; esac
case "$TAG" in v[0-9]*) ;; *) echo "error: tag must look like v0.61.0: $TAG" >&2; exit 2 ;; esac
case "$TAG" in *[!A-Za-z0-9.+_-]*) echo "error: bad tag: $TAG" >&2; exit 2 ;; esac

ARCHES="amd64 arm64"
DIST="$REPO/dists/$SUITE"
WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT

# ---- Package stanzas ---------------------------------------------------------------------------
mkdir -p "$WORK/pool/$TAG"
for deb in "$@"; do
  pkg="$(dpkg-deb -f "$deb" Package)"
  if [ "$pkg" != solidcraft ]; then
    echo "error: $deb is package '$pkg', not solidcraft" >&2
    exit 1
  fi
  arch="$(dpkg-deb -f "$deb" Architecture)"
  case " $ARCHES " in *" $arch "*) ;; *) echo "error: $deb: unexpected architecture $arch" >&2; exit 1 ;; esac
  cp -- "$deb" "$WORK/pool/$TAG/"
done

for arch in $ARCHES; do
  dir="$DIST/main/binary-$arch"
  mkdir -p "$dir"
  touch "$dir/Packages"
  # Stanzas for this architecture's new files (Filename: pool/<tag>/<file>).
  # (apt-ftparchive's --arch goes by the file name, *_<arch>.deb, which release assets don't use:
  # filter on the control field instead.)
  (cd "$WORK" && apt-ftparchive packages "pool/$TAG") >"$WORK/new-$arch"
  awk -v RS= -v ORS='\n\n' -v a="$arch" '$0 ~ ("\nArchitecture: " a "\n")' "$WORK/new-$arch" >"$WORK/add-$arch"
  [ -s "$WORK/add-$arch" ] || continue
  # Drop old stanzas for the same files, then append the new ones.
  grep '^Filename: ' "$WORK/add-$arch" | sed 's/^Filename: //' >"$WORK/names-$arch"
  awk -v RS= -v ORS='\n\n' -v names="$WORK/names-$arch" '
    BEGIN { while ((getline n < names) > 0) skip[n] = 1 }
    { if (match($0, /(^|\n)Filename: [^\n]*/)) {
        f = substr($0, RSTART, RLENGTH); sub(/^\n?Filename: /, "", f)
        if (f in skip) next
      }
      print }' "$dir/Packages" >"$WORK/kept-$arch"
  cat "$WORK/kept-$arch" "$WORK/add-$arch" >"$dir/Packages"
  echo "$SUITE/$arch: $(grep -c '^Package: ' "$dir/Packages") package versions"
done

# ---- Indexes, Release and signatures -----------------------------------------------------------
for arch in $ARCHES; do
  dir="$DIST/main/binary-$arch"
  gzip -9 -n -c "$dir/Packages" >"$dir/Packages.gz"
done
# The hashes the previous Release named: their by-hash copies stay for clients (and caches)
# that still hold that Release. Older copies go.
keep="$WORK/keep-hashes"
if [ -f "$DIST/Release" ]; then
  awk '/^ [0-9a-f]+ +[0-9]+ main\/binary-[a-z0-9]+\/Packages/ { print $1 }' "$DIST/Release" >"$keep"
else
  : >"$keep"
fi
# by-hash is moved out of the way so the Release lists only the indexes themselves.
for arch in $ARCHES; do
  dir="$DIST/main/binary-$arch"
  if [ -d "$dir/by-hash" ]; then
    mkdir -p "$WORK/by-hash-$arch"
    cp -a "$dir/by-hash/." "$WORK/by-hash-$arch/"
    rm -rf -- "$dir/by-hash"
  fi
done
rm -f "$DIST/Release" "$DIST/Release.gpg" "$DIST/InRelease"
apt-ftparchive \
  -o APT::FTPArchive::Release::Origin=SolidCraft \
  -o APT::FTPArchive::Release::Label=SolidCraft \
  -o "APT::FTPArchive::Release::Suite=$SUITE" \
  -o "APT::FTPArchive::Release::Codename=$SUITE" \
  -o "APT::FTPArchive::Release::Architectures=$ARCHES" \
  -o APT::FTPArchive::Release::Components=main \
  -o "APT::FTPArchive::Release::Description=SolidCraft, open-source parametric 3D CAD ($SUITE)" \
  -o APT::FTPArchive::Release::Acquire-By-Hash=yes \
  release "$DIST" >"$WORK/Release"
mv "$WORK/Release" "$DIST/Release"

# by-hash copies: a client that reads a new InRelease while a cache still serves the old
# Packages (or the other way round) fetches the index by its hash instead and never sees a
# hash mismatch.
for arch in $ARCHES; do
  dir="$DIST/main/binary-$arch"
  for algo in SHA256 SHA512; do
    [ -d "$WORK/by-hash-$arch/$algo" ] || continue
    for old in "$WORK/by-hash-$arch/$algo"/*; do
      [ -e "$old" ] || continue
      if grep -qxF "$(basename "$old")" "$keep"; then
        mkdir -p "$dir/by-hash/$algo"
        cp -- "$old" "$dir/by-hash/$algo/"
      fi
    done
  done
  # apt asks for the strongest hash the Release lists (SHA512); SHA256 for older clients.
  for algo in SHA256 SHA512; do
    sum="${algo,,}sum"
    mkdir -p "$dir/by-hash/$algo"
    for f in Packages Packages.gz; do
      cp -- "$dir/$f" "$dir/by-hash/$algo/$("$sum" "$dir/$f" | cut -d' ' -f1)"
    done
  done
done

gpg_args=(--batch --yes --pinentry-mode loopback --digest-algo SHA512)
[ -n "${APT_SIGNING_FPR:-}" ] && gpg_args+=(--local-user "$APT_SIGNING_FPR")
[ -n "${APT_SIGNING_PASSPHRASE_FILE:-}" ] && gpg_args+=(--passphrase-file "$APT_SIGNING_PASSPHRASE_FILE")
gpg "${gpg_args[@]}" --armor --detach-sign --output "$DIST/Release.gpg" "$DIST/Release"
gpg "${gpg_args[@]}" --clearsign --output "$DIST/InRelease" "$DIST/Release"
gpg --batch --verify "$DIST/InRelease" 2>&1 | grep -E 'Good signature|using' || { echo "error: InRelease does not verify" >&2; exit 1; }
echo "signed dists/$SUITE"
