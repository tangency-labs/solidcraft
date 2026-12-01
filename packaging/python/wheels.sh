#!/usr/bin/env bash
# The Python wheel of the `solidcraft` client (python/, docs/python-api.md) and the CLI archives it
# downloads (python/src/solidcraft/_download.py). The macOS, Linux and FreeBSD packages carry the
# launcher as solidcraft-cli, so their package jobs write the real CLI alone and this script copies
# those archives. Windows keeps the real CLI in its package: its archive is made from the portable
# zip's signed solidcraft-cli.exe.
#
#   VERSION=<version> packaging/python/wheels.sh [ARTIFACTS] [OUT]
#
# ARTIFACTS holds the release packages (release.yml downloads them there), beside the CLI-only
# archive each package job writes:
#   solidcraft-cli-<version>-linux-<arch>.tar.gz
#   solidcraft-cli-<version>-freebsd-x86_64.tar.gz
#   solidcraft-<version>-windows-<arch>-portable.zip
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

# cli_dir <name> <binary>: $WORK/<name>/ with the binary and the licence files, as the macOS CLI zip has.
cli_dir() {
  mkdir -p "$WORK/$1"
  cp "$2" "$WORK/$1/"
  chmod +x "$WORK/$1/$(basename "$2")"
  cp "$ROOT/LICENSE-MIT" "$ROOT/LICENSE-APACHE" "$ROOT/NOTICE" "$ROOT/THIRD-PARTY-LICENSES.txt" "$WORK/$1/"
}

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
  zip="$IN/solidcraft-$VERSION-windows-$arch-portable.zip"
  [ -f "$zip" ] || { echo "wheels.sh: missing $zip" >&2; exit 1; }
  mkdir -p "$WORK/pkg-windows-$arch"
  unzip -q "$zip" -d "$WORK/pkg-windows-$arch"
  name="solidcraft-cli-$VERSION-windows-$arch"
  cli_dir "$name" "$(find_one "$WORK/pkg-windows-$arch" solidcraft-cli.exe)"
  (cd "$WORK" && zip -qr -9 "$OUT/$name.zip" "$name")
done

xtask python wheel --platform any --version "$VERSION" --out "$OUT"
ls -l "$OUT"
