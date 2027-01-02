#!/usr/bin/env bash
# Build and package SolidCraft for FreeBSD:
#
#   $DIST/solidcraft-<version>-freebsd-x86_64.tar.gz   a /usr/local-style tree:
#       solidcraft-<version>-freebsd-x86_64/{bin, share/applications, share/icons, share/mime,
#       share/metainfo, share/doc/solidcraft}
#
# Install by copying the tree's contents into /usr/local:
#   tar -xzf solidcraft-<version>-freebsd-x86_64.tar.gz --strip-components 1 -C /usr/local
#
# Usage: packaging/freebsd/package.sh [--skip-build]
# Needs: bash, cargo, and the packages installed by release.yml's FreeBSD job.
# Adapted from PhotoCraft's packaging (storytold/photocraft, Apache-2.0; see ATTRIBUTION.md).
set -euo pipefail
# shellcheck source=../env.sh
. "$(dirname "${BASH_SOURCE[0]}")/../env.sh"
LINUX="$ROOT/assets/platforms/linux"

SKIP_BUILD=0
while [ $# -gt 0 ]; do
  case "$1" in
    --skip-build) SKIP_BUILD=1; shift ;;
    -h | --help) sed -n '2,13p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

# FreeBSD's uname says amd64; release file names use x86_64 like the Linux ones.
case "$(uname -m)" in
  amd64 | x86_64) ARCH=x86_64 ;;
  arm64 | aarch64) ARCH=aarch64 ;;
  *) echo "unsupported architecture $(uname -m)" >&2; exit 2 ;;
esac
BASENAME="solidcraft-$VERSION-freebsd-$ARCH"
echo "==> SolidCraft $VERSION for FreeBSD $ARCH"

# The package ships stripped, so the line tables the release profile keeps (for Windows' .pdb)
# would be thrown away here: leave them out. Measured on a clean 16-vCPU build of the app and the
# CLI: 14m20s with them, 12m41s without, and 2.3 GB instead of 0.6 GB for the unstripped app the
# linker writes. The crash symbol index reads the symbol table, which stays (docs/crash-reports.md).
export CARGO_PROFILE_RELEASE_DEBUG="${CARGO_PROFILE_RELEASE_DEBUG:-false}"
# The release VM has 12 GB; full parallelism on the biggest crates runs it out of memory.
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
if [ "$SKIP_BUILD" = 0 ]; then
  (cd "$ROOT" && cargo build --release --locked -p solidcraft -p solidcraft-cli)
fi
WORK="$CARGO_TARGET_DIR/freebsd-package"
STAGE="$WORK/$BASENAME"
BIN="$CARGO_TARGET_DIR/release"
rm -rf "$WORK"

# FreeBSD's install(1) has no -D: create the directories first.
mkdir -p "$STAGE/bin" "$STAGE/share/applications" "$STAGE/share/mime/packages" "$STAGE/share/thumbnailers" \
  "$STAGE/share/metainfo" "$STAGE/share/icons" "$STAGE/share/doc/solidcraft" "$STAGE/share/solidcraft"
install -m 755 "$BIN/solidcraft" "$STAGE/bin/solidcraft"
# One engine binary per package: solidcraft-cli is the launcher that starts bin/solidcraft as the
# CLI (apps/solidcraft-cli/src/bundle_stub.rs). The real CLI ships in the CLI archive below.
install -m 755 "$BIN/solidcraft-cli-bundle" "$STAGE/bin/solidcraft-cli"
strip "$STAGE/bin/solidcraft" "$STAGE/bin/solidcraft-cli" 2>/dev/null || true
# The crash symbol index: the app ships stripped, so its frame names live here
# (docs/crash-reports.md). Written from the unstripped binary; strip does not move addresses.
(cd "$ROOT" && cargo xtask symbols "$BIN/solidcraft" --out "$WORK/index/SolidCraft.sym.gz")
install -m 644 "$WORK/index/SolidCraft.sym.gz" "$STAGE/share/solidcraft/SolidCraft.sym.gz"
# The desktop entry, MIME type, metainfo and icons are the freedesktop files Linux ships.
install -m 644 "$LINUX/$APP_ID.desktop" "$STAGE/share/applications/$APP_ID.desktop"
install -m 644 "$LINUX/$APP_ID.workshop-links.desktop" "$STAGE/share/applications/$APP_ID.workshop-links.desktop"
install -m 644 "$LINUX/$APP_ID.mime.xml" "$STAGE/share/mime/packages/$APP_ID.xml"
install -m 644 "$LINUX/$APP_ID.thumbnailer" "$STAGE/share/thumbnailers/$APP_ID.thumbnailer"
sed -e "s/@VERSION@/$VERSION/g" -e "s/@DATE@/$SOLIDCRAFT_BUILD_DATE/g" \
  "$LINUX/$APP_ID.metainfo.xml.in" >"$STAGE/share/metainfo/$APP_ID.metainfo.xml"
make_icons "$BIN/solidcraft-cli" "$WORK/icons"
cp -R "$WORK/icons/hicolor" "$STAGE/share/icons/"
copy_docs "$STAGE/share/doc/solidcraft"

# The real CLI alone, for headless use and the Python client (packaging/python/wheels.sh).
CLI_DIR="$WORK/cli/solidcraft-cli-$VERSION-freebsd-$ARCH"
mkdir -p "$CLI_DIR"
install -m 755 "$BIN/solidcraft-cli" "$CLI_DIR/solidcraft-cli"
strip "$CLI_DIR/solidcraft-cli" 2>/dev/null || true
copy_docs "$CLI_DIR"
tar -C "$WORK/cli" -czf "$DIST/solidcraft-cli-$VERSION-freebsd-$ARCH.tar.gz" "solidcraft-cli-$VERSION-freebsd-$ARCH"
echo "wrote $DIST/solidcraft-cli-$VERSION-freebsd-$ARCH.tar.gz"

for f in bin/solidcraft bin/solidcraft-cli share/solidcraft/SolidCraft.sym.gz "share/applications/$APP_ID.desktop" "share/applications/$APP_ID.workshop-links.desktop" \
  "share/thumbnailers/$APP_ID.thumbnailer" "share/icons/hicolor/256x256/apps/$APP_ID.png" "share/icons/hicolor/256x256/mimetypes/$APP_ID.part.png" share/doc/solidcraft/LICENSE-MIT \
  share/doc/solidcraft/LICENSE-APACHE share/doc/solidcraft/THIRD-PARTY-LICENSES.txt; do
  if [ ! -e "$STAGE/$f" ]; then echo "error: $f is missing from the package" >&2; exit 1; fi
done

tar -C "$WORK" -czf "$DIST/$BASENAME.tar.gz" "$BASENAME"
echo "wrote $DIST/$BASENAME.tar.gz"
"$STAGE/bin/solidcraft-cli" --version
echo "==> done"
