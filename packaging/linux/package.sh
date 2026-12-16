#!/usr/bin/env bash
# Build and package SolidCraft for Linux (<arch> is x86_64, aarch64 or riscv64):
#
#   $DIST/solidcraft-<version>-linux-<arch>.AppImage        any distro with glibc >= the build host's
#   $DIST/solidcraft-<version>-linux-<arch>.AppImage.zsync  delta updates (needs zsyncmake)
#   $DIST/solidcraft-<version>-linux-<arch>.deb             Debian, Ubuntu, Mint, Pop!_OS, ...
#   $DIST/solidcraft-<version>-linux-<arch>.rpm             Fedora, openSUSE, RHEL, ...
#   $DIST/solidcraft-<version>-linux-<arch>.tar.gz          plain FHS-style tree (bin/, share/)
#
# Usage: packaging/linux/package.sh [--skip-build] [--formats "appimage deb rpm tar"]
#
# For a local cross-build, set CROSS_TARGET (Rust target) and CROSS_ARCH (package arch).
# Example with a configured linker and sysroot, using QEMU_LD_PREFIX for the target loader:
#   CROSS_TARGET=riscv64gc-unknown-linux-gnu CROSS_ARCH=riscv64 CROSS_STRIP=riscv64-linux-gnu-strip \
#     CROSS_RUNNER=qemu-riscv64 packaging/linux/package.sh --formats "deb rpm tar"
# Omit CROSS_RUNNER if the host can run the packaged CLI directly.
#
# Needs: cargo; nfpm for deb/rpm (https://nfpm.goreleaser.com); appimagetool for the AppImage
# (downloaded into $CARGO_TARGET_DIR if missing). Build on an old distro (CI: Ubuntu 22.04,
# glibc 2.35) so the binaries run on newer ones. Optional: desktop-file-validate, appstreamcli,
# zsyncmake (the zsync package) for the AppImage's .zsync.
# Adapted from PhotoCraft's packaging (storytold/photocraft, Apache-2.0; see ATTRIBUTION.md).
set -euo pipefail
# shellcheck source=../env.sh
. "$(dirname "${BASH_SOURCE[0]}")/../env.sh"
HERE="$ROOT/packaging/linux"

SKIP_BUILD=0
FORMATS="appimage deb rpm tar"
while [ $# -gt 0 ]; do
  case "$1" in
    --skip-build) SKIP_BUILD=1; shift ;;
    --formats) FORMATS="$2"; shift 2 ;;
    -h | --help) sed -n '2,22p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

ARCH="${CROSS_ARCH:-$(uname -m)}"
case "$ARCH" in
  riscv64) DEB_ARCH=riscv64 ;;
  x86_64) DEB_ARCH=amd64 ;;
  aarch64 | arm64) ARCH=aarch64; DEB_ARCH=arm64 ;;
  *) echo "unsupported architecture $ARCH" >&2; exit 2 ;;
esac
export SOLIDCRAFT_MAINTAINER="${SOLIDCRAFT_MAINTAINER:-Tangency Labs <contact@tangencylabs.io>}"
BASENAME="solidcraft-$VERSION-linux-$ARCH"

echo "==> SolidCraft $VERSION for Linux $ARCH ($FORMATS)"

# The package ships stripped, so the line tables the release profile keeps (for Windows' .pdb)
# would be thrown away here: leave them out. Measured on a clean 16-vCPU build of the app and the
# CLI: 14m20s with them, 12m41s without, and 2.3 GB instead of 0.6 GB for the unstripped app the
# linker writes. The crash symbol index reads the symbol table, which stays (docs/crash-reports.md).
export CARGO_PROFILE_RELEASE_DEBUG="${CARGO_PROFILE_RELEASE_DEBUG:-false}"
if [ "$SKIP_BUILD" = 0 ]; then
  if [ -n "${CROSS_TARGET:-}" ]; then
    (cd "$ROOT" && cargo build --release --locked -p solidcraft -p solidcraft-cli --target "$CROSS_TARGET")
    BIN="$CARGO_TARGET_DIR/$CROSS_TARGET/release"
  else
    (cd "$ROOT" && cargo build --release --locked -p solidcraft -p solidcraft-cli)
    BIN="$CARGO_TARGET_DIR/release"
  fi
else
  if [ -n "${CROSS_TARGET:-}" ]; then
    BIN="$CARGO_TARGET_DIR/$CROSS_TARGET/release"
  else
    BIN="$CARGO_TARGET_DIR/release"
  fi
fi
# Insert > McMaster-Carr's window, a program of its own so the app never links WebKitGTK
# (crates/mcmaster): built where WebKitGTK's headers are (libwebkit2gtk-4.1-dev), and left out
# elsewhere (cross builds), where the button opens mcmaster.com in the system's browser instead.
MCMASTER=0
if [ -z "${CROSS_TARGET:-}" ] && pkg-config --exists webkit2gtk-4.1 2>/dev/null; then
  if [ "$SKIP_BUILD" = 0 ]; then
    (cd "$ROOT" && cargo build --release --locked -p solidcraft-mcmaster --features webview --bin solidcraft-mcmaster)
  fi
  [ -x "$BIN/solidcraft-mcmaster" ] && MCMASTER=1
else
  echo "note: no WebKitGTK 4.1 headers here: the package has no McMaster-Carr window (the button opens the site in the browser)"
fi
WORK="$CARGO_TARGET_DIR/linux-package"
STAGE="$WORK/root"
rm -rf "$WORK"

# The crash symbol index: the app ships stripped, so its frame names live here
# (docs/crash-reports.md). Written from the unstripped binary; strip does not move addresses.
(cd "$ROOT" && cargo xtask symbols "$BIN/solidcraft" --out "$WORK/index/SolidCraft.sym.gz")

# ---- stage an FHS tree (shared by every format) -------------------------------------------------
# One engine binary per package: solidcraft-cli is the launcher that starts solidcraft as the CLI
# (apps/solidcraft-cli/src/bundle_stub.rs). The real CLI ships on its own for headless use, in
# solidcraft-cli-<version>-linux-<arch>.tar.gz below.
install -Dm755 "$BIN/solidcraft" "$STAGE/usr/bin/solidcraft"
install -Dm755 "$BIN/solidcraft-cli-bundle" "$STAGE/usr/bin/solidcraft-cli"
# The host strip may not understand the target binaries. Report that error on a cross-build.
strip_binaries() {
  if [ -n "${CROSS_TARGET:-}" ]; then
    "${CROSS_STRIP:-strip}" "$@"
  else
    strip "$@" 2>/dev/null || true
  fi
}
strip_binaries "$STAGE/usr/bin/solidcraft" "$STAGE/usr/bin/solidcraft-cli"
install -Dm644 "$WORK/index/SolidCraft.sym.gz" "$STAGE/usr/lib/solidcraft/SolidCraft.sym.gz"
# Not on PATH: the app finds it in ../lib/solidcraft (crates/mcmaster/src/launcher.rs). It needs
# libwebkit2gtk-4.1 at run time, which the deb and rpm recommend, the Snap's gnome extension
# carries, and an AppImage, tarball or Flatpak takes from the system when it is there.
if [ "$MCMASTER" = 1 ]; then
  install -Dm755 "$BIN/solidcraft-mcmaster" "$STAGE/usr/lib/solidcraft/solidcraft-mcmaster"
  strip_binaries "$STAGE/usr/lib/solidcraft/solidcraft-mcmaster"
fi
install -Dm644 "$ROOT/assets/platforms/linux/$APP_ID.desktop" "$STAGE/usr/share/applications/$APP_ID.desktop"
# solidcraft:// links: a hidden entry of their own, so the visible one opens files as it always has.
install -Dm644 "$ROOT/assets/platforms/linux/$APP_ID.workshop-links.desktop" "$STAGE/usr/share/applications/$APP_ID.workshop-links.desktop"
install -Dm644 "$ROOT/assets/platforms/linux/$APP_ID.mime.xml" "$STAGE/usr/share/mime/packages/$APP_ID.xml"
mkdir -p "$STAGE/usr/share/metainfo"
sed -e "s/@VERSION@/$VERSION/g" -e "s/@DATE@/$SOLIDCRAFT_BUILD_DATE/g" \
  "$ROOT/assets/platforms/linux/$APP_ID.metainfo.xml.in" >"$STAGE/usr/share/metainfo/$APP_ID.metainfo.xml"
make_icons "$BIN/solidcraft-cli" "$WORK/icons"
mkdir -p "$STAGE/usr/share/icons"
cp -R "$WORK/icons/hicolor" "$STAGE/usr/share/icons/"
mkdir -p "$STAGE/usr/share/doc/solidcraft"
copy_docs "$STAGE/usr/share/doc/solidcraft"

# The real CLI alone, for headless use and the Python client (packaging/python/wheels.sh): the
# package above carries the launcher, so the CLI is published beside it, with the licence files.
CLI_DIR="$WORK/cli/solidcraft-cli-$VERSION-linux-$ARCH"
mkdir -p "$CLI_DIR"
install -m 755 "$BIN/solidcraft-cli" "$CLI_DIR/solidcraft-cli"
strip_binaries "$CLI_DIR/solidcraft-cli"
copy_docs "$CLI_DIR"
tar -C "$WORK/cli" -czf "$DIST/solidcraft-cli-$VERSION-linux-$ARCH.tar.gz" "solidcraft-cli-$VERSION-linux-$ARCH"
echo "wrote $DIST/solidcraft-cli-$VERSION-linux-$ARCH.tar.gz"

if command -v desktop-file-validate >/dev/null; then
  desktop-file-validate "$STAGE/usr/share/applications/$APP_ID.desktop" "$STAGE/usr/share/applications/$APP_ID.workshop-links.desktop"
fi
if command -v appstreamcli >/dev/null; then
  appstreamcli validate --no-net --explain "$STAGE/usr/share/metainfo/$APP_ID.metainfo.xml"
fi

has() { case " $FORMATS " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }

# ---- .tar.gz ------------------------------------------------------------------------------------
if has tar; then
  mkdir -p "$WORK/tar"
  cp -R "$STAGE/usr" "$WORK/tar/$BASENAME"
  tar -C "$WORK/tar" -czf "$DIST/$BASENAME.tar.gz" "$BASENAME"
  echo "wrote $DIST/$BASENAME.tar.gz"
fi

# ---- .deb / .rpm --------------------------------------------------------------------------------
if has deb || has rpm; then
  command -v nfpm >/dev/null || { echo "error: nfpm not found (https://nfpm.goreleaser.com/install/)" >&2; exit 1; }
  export VERSION
  export NFPM_ARCH="$DEB_ARCH"
  # nfpm expands env vars in fields like `version` and `arch`, but not in `contents[].src`.
  sed "s|\${STAGE}|$STAGE|g" "$HERE/nfpm.yaml" >"$WORK/nfpm.yaml"
  if [ "$MCMASTER" = 1 ]; then
    printf '  - src: %s\n    dst: %s\n    file_info: { mode: 0755 }\n' \
      "$STAGE/usr/lib/solidcraft/solidcraft-mcmaster" /usr/lib/solidcraft/solidcraft-mcmaster >>"$WORK/nfpm.yaml"
  fi
  for fmt in deb rpm; do
    if has "$fmt"; then (cd "$ROOT" && nfpm package -f "$WORK/nfpm.yaml" -p "$fmt" -t "$DIST/$BASENAME.$fmt"); fi
  done
fi

# ---- AppImage -----------------------------------------------------------------------------------
if has appimage; then
  APPDIR="$WORK/SolidCraft.AppDir"
  cp -R "$STAGE" "$APPDIR"
  mv "$APPDIR/usr/share/doc" "$WORK/doc-unused"
  # AppRun is a script, not a symlink: it installs the .desktop entry and icons into
  # $XDG_DATA_HOME before launching, so Wayland compositors can resolve the window's app_id to
  # our icon.
  install -Dm755 "$HERE/AppRun" "$APPDIR/AppRun"
  cp "$ROOT/assets/platforms/linux/$APP_ID.desktop" "$APPDIR/$APP_ID.desktop"
  cp "$WORK/icons/hicolor/256x256/apps/$APP_ID.png" "$APPDIR/$APP_ID.png"
  ln -s "$APP_ID.png" "$APPDIR/.DirIcon"

  TOOL="${APPIMAGETOOL:-$(command -v appimagetool || true)}"
  if [ -z "$TOOL" ]; then
    TOOL="$CARGO_TARGET_DIR/appimagetool-$ARCH.AppImage"
    if [ ! -x "$TOOL" ]; then
      curl -fsSL -o "$TOOL" "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-$ARCH.AppImage"
      chmod +x "$TOOL"
    fi
  fi
  OUT="$DIST/$BASENAME.AppImage"
  APPDIR="$(cd "$APPDIR" && pwd)"
  TOOL="$(cd "$(dirname "$TOOL")" && pwd)/$(basename "$TOOL")"
  rm -f "$OUT.zsync"
  # Update information: AppImageUpdate and the like fetch only the changed blocks of a newer
  # release through the .zsync published next to each AppImage. `latest` is the newest published
  # release that is not a pre-release.
  REPO="${GITHUB_REPOSITORY:-bherbruck/solidcraft}"
  UPDATE_INFO="gh-releases-zsync|${REPO%%/*}|${REPO#*/}|latest|solidcraft-*-linux-$ARCH.AppImage.zsync"
  # Extract-and-run: works without FUSE (containers, CI). With zsyncmake on the host appimagetool
  # also writes the .zsync, into its working directory, hence the cd.
  (cd "$DIST" && ARCH="$ARCH" APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" --no-appstream -u "$UPDATE_INFO" "$APPDIR" "$OUT")
  echo "wrote $OUT"
  if [ -s "$OUT.zsync" ]; then
    echo "wrote $OUT.zsync"
  else
    warn "zsyncmake not found, so $OUT.zsync was not written; AppImage delta updates need it"
  fi
fi

if [ -n "${CROSS_TARGET:-}" ] && [ -n "${CROSS_RUNNER:-}" ]; then
  # The launcher would exec the app outside the runner. Pass its arguments to the app directly.
  "$CROSS_RUNNER" "$STAGE/usr/bin/solidcraft" --cli --version
else
  "$STAGE/usr/bin/solidcraft-cli" --version
fi
echo "==> done"
ls -lh "$DIST"
