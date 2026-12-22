#!/usr/bin/env bash
# Build and package SolidCraft for macOS:
#
#   $DIST/solidcraft-<version>-macos-<arch>.dmg        SolidCraft.app (with solidcraft-cli and the
#                                                      Quick Look extensions inside) on a
#                                                      drag-to-Applications DMG with a drawn window
#                                                      (assets/platforms/macos/dmg)
#   $DIST/solidcraft-cli-<version>-macos-<arch>.zip    the headless CLI with the licence files
#
# Usage: packaging/macos/package.sh [--arch universal|aarch64|x86_64] [--skip-build] [--sign]
#        packaging/macos/package.sh --build-only <rust-target>
#
# --build-only builds just that target (aarch64-apple-darwin or x86_64-apple-darwin) and stops,
# so the release workflow can build each architecture on its own runner; a later
# `--arch <arch> --skip-build` run (or `--arch universal`, which joins both) packages the binaries it
# finds under $CARGO_TARGET_DIR/<target>/release/.
#
# Signing: with --sign, MACOS_SIGN_IDENTITY (a "Developer ID Application: ..." name or its SHA-1
# hash, found in the keychain) signs the app, the CLI and the DMG with the hardened runtime and a
# secure timestamp. With the App Store Connect API key as well (APPLE_API_KEY_PATH = the .p8 file,
# APPLE_API_KEY_ID, APPLE_API_ISSUER) the app, the DMG and the CLI zip are notarized; the app
# and the DMG are stapled. Without --sign the app is ad-hoc signed, not notarized: first launch needs
# right-click > Open.
# Adapted from PhotoCraft's packaging (storytold/photocraft, Apache-2.0; see ATTRIBUTION.md).
set -euo pipefail
# shellcheck source=../env.sh
. "$(dirname "${BASH_SOURCE[0]}")/../env.sh"
# The same reverse-DNS id as the Linux APP_ID.
MACOS_BUNDLE_ID=io.tangencylabs.solidcraft

# sign_code <path> [identifier] [entitlements] [always]: Developer ID with the hardened runtime and
# a secure timestamp, or the ad-hoc signature (Apple silicon refuses unsigned code) without an
# identity. The entitlements go on Developer ID signatures only, or on every signature with
# `always` (the Quick Look extensions' sandbox, which macOS requires before it loads them).
sign_code() {
  local path="$1" identifier="${2:-}" entitlements="${3:-}" always="${4:-}"
  local args=(--force)
  if [ -n "$SIGN_IDENTITY" ]; then
    args+=(--sign "$SIGN_IDENTITY" --options runtime --timestamp)
  else
    args+=(--sign - --timestamp=none)
  fi
  if [ -n "$identifier" ]; then args+=(--identifier "$identifier"); fi
  if [ -n "$entitlements" ] && { [ -n "$SIGN_IDENTITY" ] || [ "$always" = always ]; }; then
    args+=(--entitlements "$entitlements")
  fi
  codesign "${args[@]}" "$path"
}

# notarize <path>: submit to Apple and wait up to 30 minutes; a rejection or timeout fails the
# build, and a rejection prints Apple's log.
notarize() {
  local out
  # Not fatal here: the status check below is the only failure path, so the log is always fetched.
  out="$(xcrun notarytool submit "$1" --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY_ID" \
    --issuer "$APPLE_API_ISSUER" --wait --timeout 30m --output-format json || true)"
  echo "$out"
  local id
  id="$(printf '%s' "$out" | /usr/bin/plutil -extract id raw -o - - 2>/dev/null || true)"
  if [ "$(printf '%s' "$out" | /usr/bin/plutil -extract status raw -o - - 2>/dev/null || true)" != Accepted ]; then
    if [ -n "$id" ]; then
      xcrun notarytool log "$id" --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER" >&2 || true
    fi
    echo "notarization of $1 was not accepted" >&2
    return 1
  fi
}

# staple <path>: stapling can fail with error 65 for a while after Apple accepts a submission, so
# try a few times.
staple() {
  local i
  for i in 1 2 3 4 5 6; do
    if xcrun stapler staple "$1"; then return 0; fi
    echo "stapler staple failed (attempt $i), retrying" >&2
    sleep "${STAPLE_RETRY_SLEEP:-20}"
  done
  echo "could not staple $1" >&2
  return 1
}

# validate <path>: stapler validate looks the ticket up at Apple and can lose the connection
# ("The network connection was lost", error 68), so try it a few times as staple does.
validate() {
  local i
  for i in 1 2 3 4 5 6; do
    if xcrun stapler validate "$1"; then return 0; fi
    echo "stapler validate failed (attempt $i), retrying" >&2
    sleep "${STAPLE_RETRY_SLEEP:-20}"
  done
  echo "could not validate the staple of $1" >&2
  return 1
}

ARCH=universal
SKIP_BUILD=0
BUILD_ONLY=
SIGN=0
while [ $# -gt 0 ]; do
  case "$1" in
    --arch) ARCH="$2"; shift 2 ;;
    --skip-build) SKIP_BUILD=1; shift ;;
    --build-only)
      BUILD_ONLY="${2:-}"
      if [ -z "$BUILD_ONLY" ]; then echo "--build-only needs a target" >&2; exit 2; fi
      shift 2 ;;
    --sign) SIGN=1; shift ;;
    -h | --help) sed -n '2,23p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
case "$ARCH" in
  universal) TARGETS=(aarch64-apple-darwin x86_64-apple-darwin) ;;
  aarch64) TARGETS=(aarch64-apple-darwin) ;;
  x86_64) TARGETS=(x86_64-apple-darwin) ;;
  *) echo "unknown --arch $ARCH" >&2; exit 2 ;;
esac

if [ -n "$BUILD_ONLY" ] && [ "$SKIP_BUILD" = 1 ]; then
  echo "--skip-build and --build-only exclude each other" >&2; exit 2
fi
if [ -n "$BUILD_ONLY" ] && [ "$SIGN" = 1 ]; then
  echo "--build-only builds nothing to sign: drop --sign" >&2; exit 2
fi
SIGN_IDENTITY=
NOTARIZE=0
if [ "$SIGN" = 1 ]; then
  SIGN_IDENTITY="${MACOS_SIGN_IDENTITY:-}"
  if [ -z "$SIGN_IDENTITY" ]; then echo "--sign needs MACOS_SIGN_IDENTITY" >&2; exit 2; fi
  if [ -n "${APPLE_API_KEY_PATH:-}" ] && [ -n "${APPLE_API_KEY_ID:-}" ] && [ -n "${APPLE_API_ISSUER:-}" ]; then
    NOTARIZE=1
  else
    echo "==> Developer ID signing without notarization: the APPLE_API_* settings are incomplete"
  fi
else
  echo "==> no --sign: ad-hoc signing, no notarization"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# Keep in sync with LSMinimumSystemVersion in Info.plist.in.
export MACOSX_DEPLOYMENT_TARGET=11.0

# The newest installed Xcode 26, by the version inside the bundle and not its name: Xcode.app can be
# one too. Betas are left out.
newest_xcode_26() {
  local app version
  for app in /Applications/Xcode*.app; do
    case "$app" in *[Bb]eta*) continue ;; esac
    version="$(/usr/bin/plutil -extract CFBundleShortVersionString raw -o - "$app/Contents/Info.plist" 2>/dev/null || true)"
    case "$version" in 26 | 26.*) printf '%s %s\n' "$version" "$app" ;; esac
  done | sort -V | tail -n 1 | cut -d ' ' -f 2-
}

# macOS draws an app's windows in the style of the SDK the app was linked with: an app linked with an
# SDK older than 26 gets small window buttons and window corners on macOS 26. The macos-15 runners
# have Xcode 26 but select Xcode 16, so use the newest Xcode 26 unless the caller chose a toolchain.
# The oldest macOS the app runs on is set above and does not change.
if [ -z "${DEVELOPER_DIR:-}" ] && [ -z "${SDKROOT:-}" ]; then
  sdk_version="$(xcrun --sdk macosx --show-sdk-version)"
  if [ "${sdk_version%%.*}" -lt 26 ]; then
    xcode="$(newest_xcode_26)"
    if [ -n "$xcode" ]; then
      export DEVELOPER_DIR="$xcode/Contents/Developer"
    else
      warn "macOS: no Xcode 26 found; SDK $sdk_version gives the app small window buttons on macOS 26"
    fi
  fi
fi
echo "==> macOS SDK $(xcrun --sdk macosx --show-sdk-version)"

# Link with Xcode's clang itself, not the /usr/bin/cc shim. With thin LTO the app's link line names
# every crate's codegen units (over 5,000 object files), close to macOS's 1 MiB limit on arguments
# plus environment. rustc writes the arguments to an @file when its own exec of the linker is too
# long, and clang does the same for ld, but the shim re-execs clang with the full list and a larger
# environment and cannot fall back: the 2026-12-09 nightly's x86_64 link failed there with
# "can't exec clang (errno=Argument list too long)". Same clang, SDK and arguments as through the
# shim (SDKROOT is what the shim would set), so the binary is the same.
SDKROOT="${SDKROOT:-$(xcrun --sdk macosx --show-sdk-path)}"
export SDKROOT
MACOS_CLANG="$(xcrun --sdk macosx --find clang)"
export CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER="${CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER:-$MACOS_CLANG}"
export CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER="${CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER:-$MACOS_CLANG}"
SHORT_VERSION="${VERSION%%-*}"
WORK="$CARGO_TARGET_DIR/macos-package"
APP="$WORK/SolidCraft.app"
DMG="$DIST/solidcraft-$VERSION-macos-$ARCH.dmg"
CLI_ZIP="$DIST/solidcraft-cli-$VERSION-macos-$ARCH.zip"

# The architecture name the app's symbol index uses, matching `std::env::consts::ARCH`.
arch_of() {
  case "$1" in
    aarch64-apple-darwin) echo aarch64 ;;
    x86_64-apple-darwin) echo x86_64 ;;
    *) echo "unknown target $1" >&2; return 1 ;;
  esac
}

# The crash symbol index for one target: the app ships stripped, so this is where its frame names
# live (docs/crash-reports.md, xtask/src/symbols.rs). Written from the unstripped binary; strip
# does not move addresses.
write_symbols() {
  local target="$1"
  (cd "$ROOT" && cargo xtask symbols "$CARGO_TARGET_DIR/$target/release/solidcraft" --out "$CARGO_TARGET_DIR/$target/release/solidcraft.sym.gz")
}

# The package ships stripped, so the line tables the release profile keeps (for Windows' .pdb)
# would be thrown away here: leave them out. Measured on a clean 16-vCPU build of the app and the
# CLI: 14m20s with them, 12m41s without, and 2.3 GB instead of 0.6 GB for the unstripped app the
# linker writes. The crash symbol index reads the symbol table, which stays (docs/crash-reports.md).
export CARGO_PROFILE_RELEASE_DEBUG="${CARGO_PROFILE_RELEASE_DEBUG:-false}"
if [ -n "$BUILD_ONLY" ]; then
  case "$BUILD_ONLY" in
    aarch64-apple-darwin | x86_64-apple-darwin) ;;
    *) echo "unknown --build-only target $BUILD_ONLY" >&2; exit 2 ;;
  esac
  echo "==> SolidCraft $VERSION for macOS ($BUILD_ONLY, build only)"
  (cd "$ROOT" && cargo build --release --locked -p solidcraft -p solidcraft-cli -p solidcraft-quicklook --target "$BUILD_ONLY")
  write_symbols "$BUILD_ONLY"
  exit 0
fi

echo "==> SolidCraft $VERSION for macOS ($ARCH)"
if [ "$SKIP_BUILD" = 0 ]; then
  args=()
  for t in "${TARGETS[@]}"; do args+=(--target "$t"); done
  (cd "$ROOT" && cargo build --release --locked -p solidcraft -p solidcraft-cli -p solidcraft-quicklook "${args[@]}")
  for t in "${TARGETS[@]}"; do write_symbols "$t"; done
fi

assert_macho_archs() {
  local bin="$1" arch="$2" want_archs lipo_info have_archs
  case "$arch" in
    universal) want_archs="arm64 x86_64" ;;
    aarch64)   want_archs="arm64" ;;
    x86_64)    want_archs="x86_64" ;;
    *) echo "error: unsupported macOS arch for lipo check: $arch" >&2; return 1 ;;
  esac
  lipo_info="$(lipo -info "$bin")"
  echo "$lipo_info"
  have_archs="$(lipo -archs "$bin" | tr ' ' '\n' | awk 'NF' | sort | paste -sd ' ' -)"
  if [ "$have_archs" != "$want_archs" ]; then
    echo "error: $(basename "$bin") architectures mismatch (want: $want_archs, has: $have_archs)" >&2
    return 1
  fi
  if [ "$arch" != universal ] && [[ "$lipo_info" != "Non-fat file:"* ]]; then
    echo "error: $(basename "$bin") must be a thin Mach-O for $arch, got: $lipo_info" >&2
    return 1
  fi
}

smoke_version() {
  local bin="$1" host_arch
  host_arch="$(uname -m)"
  if [[ "$ARCH" = universal || ( "$ARCH" = aarch64 && "$host_arch" = arm64 ) || ( "$ARCH" = x86_64 && "$host_arch" = x86_64 ) ]]; then
    "$bin" --version
  elif [[ "$ARCH" = x86_64 ]] && arch -x86_64 /usr/bin/true 2>/dev/null; then
    arch -x86_64 "$bin" --version
  elif [[ "$ARCH" = x86_64 ]]; then
    warn "macOS: skipped $(basename "$bin") --version (cannot execute $ARCH binary on $host_arch host without Rosetta)"
  else
    warn "macOS: skipped $(basename "$bin") --version (cannot execute $ARCH binary on $host_arch host)"
  fi
}

MOUNTED_MNT=""
cleanup_mount() {
  if [ -n "$MOUNTED_MNT" ]; then
    hdiutil detach "$MOUNTED_MNT" >/dev/null 2>&1 || true
    rmdir "$MOUNTED_MNT" 2>/dev/null || true
    MOUNTED_MNT=""
  fi
}
trap cleanup_mount EXIT

rm -rf "$WORK"
mkdir -p "$WORK/bin"
# The Quick Look extensions (apps/solidcraft-quicklook): Finder icons and Space previews of designs.
EXTENSIONS=(thumbnail preview)
for bin in solidcraft solidcraft-cli solidcraft-cli-bundle solidcraft-thumbnail-extension solidcraft-preview-extension; do
  inputs=()
  for t in "${TARGETS[@]}"; do inputs+=("$CARGO_TARGET_DIR/$t/release/$bin"); done
  # lipo skips a missing input without an error, which would ship a one-architecture universal app.
  for i in "${inputs[@]}"; do test -s "$i" || { echo "missing $i" >&2; exit 1; }; done
  if [ "${#inputs[@]}" -eq 1 ]; then
    cp "${inputs[0]}" "$WORK/bin/$bin"
  else
    lipo -create -output "$WORK/bin/$bin" "${inputs[@]}"
  fi
  assert_macho_archs "$WORK/bin/$bin" "$ARCH"
done
# Both programs ship without their symbol tables, as on Linux (packaging/linux/package.sh): about
# 104 MB of each architecture for the app, 86 MB for the CLI, which kept its Python wheels over
# PyPI's 100 MB limit. The app's frame names are in the symbol indexes written above instead
# (docs/crash-reports.md). Stripped here, before anything is signed, so every copy carries the same
# signed bytes.
strip "$WORK/bin/solidcraft" "$WORK/bin/solidcraft-cli"
codesign --force --sign - --timestamp=none "$WORK/bin/solidcraft-cli" # runnable here (Apple silicon) until signed for good below

# ---- SolidCraft.app ----------------------------------------------------------------------------
echo "==> assembling $APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$WORK/bin/solidcraft" "$APP/Contents/MacOS/SolidCraft"
# solidcraft-cli next to the app, as every other package has it: the agent chat starts it as the
# agent's MCP server (`solidcraft-cli mcp --connect`) and looks for it beside the running program.
# It is the launcher (apps/solidcraft-cli/src/bundle_stub.rs), not a second engine: the launcher
# starts this app's own executable as the CLI (`SolidCraft --cli …`), so the app holds one copy of
# the engine (about 0.86 GB) instead of two (about 1.36 GB).
cp "$WORK/bin/solidcraft-cli-bundle" "$APP/Contents/MacOS/solidcraft-cli"
# Apple-compiled layered icon and older-macOS fallback (regeneration: assets/README.md).
# Keep compiled resources so packaging also works on runners with older Xcode versions.
cp "$ROOT/assets/icons/app/macos/exports/Assets.car" "$APP/Contents/Resources/Assets.car"
cp "$ROOT/assets/icons/app/macos/exports/icon.icns" "$APP/Contents/Resources/SolidCraft.icns"
# The file types' document icons (CFBundleTypeIconFile and UTTypeIconFile in Info.plist).
for kind in part:Part assembly:Assembly drawing:Drawing drawing-template:DrawingTemplate; do
  cp "$ROOT/assets/icons/documents/macos/exports/${kind%%:*}.icns" "$APP/Contents/Resources/${kind#*:}.icns"
done
# The crash symbol indexes, one per architecture, beside the stripped app (docs/crash-reports.md).
if [ "$ARCH" = universal ]; then archs=(aarch64 x86_64); else archs=("$(arch_of "${TARGETS[0]}")"); fi
for arch in "${archs[@]}"; do
  cp "$CARGO_TARGET_DIR/${arch}-apple-darwin/release/solidcraft.sym.gz" "$APP/Contents/Resources/SolidCraft-$arch.sym.gz"
done
mkdir -p "$APP/Contents/Resources/Licenses"
copy_docs "$APP/Contents/Resources/Licenses"
sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHORT_VERSION@/$SHORT_VERSION/g" "$ROOT/assets/platforms/macos/Info.plist.in" >"$APP/Contents/Info.plist"
plutil -lint "$APP/Contents/Info.plist"
printf 'APPL????' >"$APP/Contents/PkgInfo"
# The Quick Look extensions: macOS registers them from Contents/PlugIns when the app is installed.
# Each is a bundle of its own (CFBundlePackageType XPC!) with a sandboxed signature.
for ext in "${EXTENSIONS[@]}"; do
  name="$(tr '[:lower:]' '[:upper:]' <<<"${ext:0:1}")${ext:1}"
  appex="$APP/Contents/PlugIns/SolidCraft$name.appex"
  mkdir -p "$appex/Contents/MacOS"
  cp "$WORK/bin/solidcraft-$ext-extension" "$appex/Contents/MacOS/solidcraft-$ext-extension"
  sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHORT_VERSION@/$SHORT_VERSION/g" \
    "$ROOT/assets/platforms/macos/${name}Extension.Info.plist.in" >"$appex/Contents/Info.plist"
  plutil -lint "$appex/Contents/Info.plist"
done
# Signature over the whole bundle. Nested code is signed first: the bundle signature refuses an
# unsigned helper in Contents/MacOS. The entitlements go on the bundle (they apply to the main
# executable): the 3D mouse driver is loaded by the app, not by the CLI. The extensions get their
# sandbox entitlements even when ad-hoc signed.
sign_code "$APP/Contents/MacOS/solidcraft-cli" "$MACOS_BUNDLE_ID.cli" "$SCRIPT_DIR/cli-entitlements.plist"
for appex in "$APP"/Contents/PlugIns/*.appex; do
  sign_code "$appex" "" "$SCRIPT_DIR/quicklook-entitlements.plist" always
done
sign_code "$APP" "" "$SCRIPT_DIR/entitlements.plist"
codesign --verify --strict --deep --verbose=2 "$APP"
if [ -n "$SIGN_IDENTITY" ]; then
  # The hardened runtime and the library-validation exception must be on the signed app.
  # Match a captured string, not a pipe: grep -q closing the pipe can SIGPIPE codesign under pipefail.
  info="$(codesign --display --verbose=2 "$APP" 2>&1)"
  grep -q 'flags=.*runtime' <<<"$info"
  info="$(codesign --display --entitlements - --xml "$APP" 2>/dev/null)"
  grep -q 'com.apple.security.cs.disable-library-validation' <<<"$info"
fi
test -x "$APP/Contents/MacOS/solidcraft-cli" || { echo "solidcraft-cli is missing from $APP" >&2; exit 1; }
for appex in "$APP"/Contents/PlugIns/SolidCraft{Thumbnail,Preview}.appex; do
  # macOS loads an extension only when it is sandboxed.
  info="$(codesign --display --entitlements - --xml "$appex" 2>/dev/null)"
  grep -q 'com.apple.security.app-sandbox' <<<"$info" || { echo "$appex is not sandboxed" >&2; exit 1; }
done
if [ "$NOTARIZE" = 1 ]; then
  # Staple the app itself, so a copy dragged out of the DMG opens offline too.
  echo "==> notarizing $APP"
  ditto -c -k --keepParent "$APP" "$WORK/SolidCraft-app.zip"
  notarize "$WORK/SolidCraft-app.zip"
  staple "$APP"
  validate "$APP"
fi

# ---- DMG ---------------------------------------------------------------------------------------
echo "==> building $DMG"
DMG_ART="$ROOT/assets/platforms/macos/dmg"
# dmgbuild (hash-pinned, packaging/macos/dmg-requirements.txt) writes the window layout, the
# background and the icon positions into the image without a Finder session.
VENV="$WORK/dmg-venv"
python3 -m venv "$VENV"
"$VENV/bin/pip" install --quiet --disable-pip-version-check --require-hashes -r "$ROOT/packaging/macos/dmg-requirements.txt"
rm -f "$DMG"
"$VENV/bin/dmgbuild" -s "$DMG_ART/settings.py" \
  -D "here=$DMG_ART" -D "app=$APP" -D "readme=$ROOT/assets/platforms/macos/README.txt" \
  -D "icns=$ROOT/assets/icons/app/macos/exports/icon.icns" \
  SolidCraft "$DMG"

# Check the image as a user gets it: mount it and look inside.
MNT="$(mktemp -d)"
hdiutil attach -readonly -nobrowse -mountpoint "$MNT" "$DMG"
MOUNTED_MNT="$MNT"
ls -la "$MNT" "$MNT/SolidCraft.app/Contents" "$MNT/SolidCraft.app/Contents/MacOS" "$MNT/SolidCraft.app/Contents/Resources"
test -L "$MNT/Applications" && test "$(readlink "$MNT/Applications")" = /Applications
# The window's look: Finder layout, background art and the volume icon.
test -s "$MNT/.DS_Store" && test -s "$MNT/.VolumeIcon.icns"
test -s "$MNT/.background.tiff"
plutil -lint "$MNT/SolidCraft.app/Contents/Info.plist"
# Check the names Finder/LaunchServices actually use, and the bundle identity.
for key in CFBundleName CFBundleDisplayName CFBundleExecutable CFBundleIconFile CFBundleIconName; do
  test "$(/usr/libexec/PlistBuddy -c "Print :$key" "$MNT/SolidCraft.app/Contents/Info.plist")" = SolidCraft
done
test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$MNT/SolidCraft.app/Contents/Info.plist")" = "$MACOS_BUNDLE_ID"
test -s "$MNT/SolidCraft.app/Contents/Resources/SolidCraft.icns"
cmp "$ROOT/assets/icons/app/macos/exports/icon.icns" "$MNT/SolidCraft.app/Contents/Resources/SolidCraft.icns"
cmp "$ROOT/assets/icons/app/macos/exports/Assets.car" "$MNT/SolidCraft.app/Contents/Resources/Assets.car"
cmp "$ROOT/assets/platforms/macos/README.txt" "$MNT/README.txt"
for app_bin in \
  "$MNT/SolidCraft.app/Contents/MacOS/SolidCraft" \
  "$MNT/SolidCraft.app/Contents/MacOS/solidcraft-cli" \
  "$MNT/SolidCraft.app/Contents/PlugIns/SolidCraftThumbnail.appex/Contents/MacOS/solidcraft-thumbnail-extension" \
  "$MNT/SolidCraft.app/Contents/PlugIns/SolidCraftPreview.appex/Contents/MacOS/solidcraft-preview-extension"; do
  assert_macho_archs "$app_bin" "$ARCH"
done
test -s "$MNT/SolidCraft.app/Contents/Resources/Licenses/THIRD-PARTY-LICENSES.txt"
# Not --strict: the mounted HFS volume adds Finder info, which strict verification rejects.
codesign --verify --deep --verbose=2 "$MNT/SolidCraft.app"
smoke_version "$MNT/SolidCraft.app/Contents/MacOS/SolidCraft"
hdiutil detach "$MNT"
rmdir "$MNT" 2>/dev/null || true
MOUNTED_MNT=""

if [ -n "$SIGN_IDENTITY" ]; then
  sign_code "$DMG"
  codesign --verify --verbose=2 "$DMG"
fi
if [ "$NOTARIZE" = 1 ]; then
  echo "==> notarizing $DMG"
  notarize "$DMG"
  staple "$DMG"
  validate "$DMG"
  # Gatekeeper's verdict on the DMG and on the app as a user gets it.
  spctl -a -t open --context context:primary-signature -vv "$DMG"
  MNT="$(mktemp -d)"
  hdiutil attach -readonly -nobrowse -mountpoint "$MNT" "$DMG"
  MOUNTED_MNT="$MNT"
  spctl --assess --type execute --verbose=4 "$MNT/SolidCraft.app"
  hdiutil detach "$MNT"
  rmdir "$MNT" 2>/dev/null || true
  MOUNTED_MNT=""
fi

# ---- CLI ---------------------------------------------------------------------------------------
echo "==> building $CLI_ZIP"
CLI_DIR="$WORK/solidcraft-cli-$VERSION-macos-$ARCH"
mkdir -p "$CLI_DIR"
cp "$WORK/bin/solidcraft-cli" "$CLI_DIR/"
assert_macho_archs "$CLI_DIR/solidcraft-cli" "$ARCH"
sign_code "$CLI_DIR/solidcraft-cli" "$MACOS_BUNDLE_ID.cli" "$SCRIPT_DIR/cli-entitlements.plist"
copy_docs "$CLI_DIR"
rm -f "$CLI_ZIP"
ditto -c -k --keepParent "$CLI_DIR" "$CLI_ZIP"
if [ "$NOTARIZE" = 1 ]; then
  # A zip of bare executables can't be stapled; Gatekeeper finds the ticket online.
  echo "==> notarizing $CLI_ZIP"
  notarize "$CLI_ZIP"
fi

smoke_version "$CLI_DIR/solidcraft-cli"
echo "==> done"
ls -lh "$DMG" "$CLI_ZIP"
