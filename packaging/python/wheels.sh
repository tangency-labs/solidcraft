#!/usr/bin/env bash
# The Python wheel of the `solidcraft` client (python/, docs/python-api.md) and the CLI archives it
# downloads (python/src/solidcraft/_download.py). Every desktop package carries the launcher as
# solidcraft-cli, so the package jobs write the real CLI alone and this script copies those archives.
#
#   VERSION=<version> packaging/python/wheels.sh [ARTIFACTS] [OUT]
#
# ARTIFACTS holds the release packages (release.yml downloads them there), beside the CLI-only
# archive each package job writes:
#   solidcraft-cli-<version>-linux-<arch>.tar.gz
#   solidcraft-cli-<version>-freebsd-x86_64.tar.gz
#   solidcraft-cli-<version>-windows-<arch>.zip
# macOS needs none: solidcraft-cli-<version>-macos-universal.zip is already the notarized CLI alone.
# OUT gets the archives and one py3-none-any wheel, which carries no binary. The bindings are
# generated from the Linux x86_64 CLI, which runs here; every binary of one release has the same
# commands.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
IN="$(cd "${1:-artifacts}" && pwd)"
OUT="${2:-$ROOT/dist/python}"
VERSION="${VERSION:?VERSION is the release version, as in Cargo.toml}"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"

xtask() { (cd "$ROOT" && cargo run -q --release -p xtask -- "$@"); }

find_one() { # <dir> <file name>: the one file of that name below dir
  local found
  found="$(find "$1" -type f -name "$2" | head -n 1)"
  [ -n "$found" ] || { echo "wheels.sh: no $2 in $1" >&2; exit 1; }
  printf '%s\n' "$found"
}

# Linux first: its x86_64 binary generates the bindings the wheel carries.
generated=false
for pkg in linux-x86_64 linux-aarch64 freebsd-x86_64; do
  archive="$IN/solidcraft-cli-$VERSION-$pkg.tar.gz"
  [ -f "$archive" ] || { echo "wheels.sh: missing $archive" >&2; exit 1; }
  mkdir -p "$WORK/pkg-$pkg"
  tar -xzf "$archive" -C "$WORK/pkg-$pkg"
  cli="$(find_one "$WORK/pkg-$pkg" solidcraft-cli)"
  chmod +x "$cli"
  if [ "$pkg" = linux-x86_64 ]; then
    # A nightly's CLI says 0.53.0; --release keeps the package downloading this release's files.
    xtask python --cli "$cli" --release "$VERSION"
    generated=true
  fi
  cp "$archive" "$OUT/"
done
$generated || { echo "wheels.sh: the bindings were not generated" >&2; exit 1; }

for arch in x64 x86 arm64; do
  zip="$IN/solidcraft-cli-$VERSION-windows-$arch.zip"
  [ -f "$zip" ] || { echo "wheels.sh: missing $zip" >&2; exit 1; }
  # The real CLI, not the package's launcher (a launcher is a few hundred KB).
  mkdir -p "$WORK/pkg-windows-$arch"
  unzip -q "$zip" -d "$WORK/pkg-windows-$arch"
  cli="$(find_one "$WORK/pkg-windows-$arch" solidcraft-cli.exe)"
  [ "$(wc -c <"$cli")" -gt 10000000 ] || { echo "wheels.sh: $zip holds no real CLI" >&2; exit 1; }
  cp "$zip" "$OUT/"
done

xtask python wheel --platform any --version "$VERSION" --out "$OUT"
ls -l "$OUT"
