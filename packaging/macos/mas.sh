#!/usr/bin/env bash
# Build and package SolidCraft for the Mac App Store (issue #26091; .github/workflows/mas-build.yml):
#
#   $DIST/solidcraft-<version>-mas.pkg    SolidCraft.app built with the `mas` feature (no updater),
#                                         sandboxed, signed for the store, in an installer package
#                                         signed for the store
#
# Usage: packaging/macos/mas.sh [--skip-build] [--adhoc] [--upload]
#        packaging/macos/mas.sh --build-only <rust-target>
#
# --skip-build  package the binaries already under $CARGO_TARGET_DIR/<target>/release/
# --build-only  build just that target (aarch64-apple-darwin or x86_64-apple-darwin) and stop, so
#               the workflow can build the two halves of the universal app on separate runners
# --adhoc       no store certificates: sign ad-hoc with the sandbox entitlements and stop at the app
#               ($DIST/solidcraft-<version>-mas-adhoc.zip), to try the sandboxed app on a Mac
# --upload      validate the package with App Store Connect and upload it (it lands in TestFlight)
#
# Store signing reads from the environment (packaging/macos/mas-signing.sh --setup sets them):
#   MAS_APP_IDENTITY        the "3rd Party Mac Developer Application: …" identity in the keychain
#   MAS_INSTALLER_IDENTITY  the "3rd Party Mac Developer Installer: …" identity
#   MAS_PROFILES_DIR        <bundle id>.provisionprofile for the app and each Quick Look extension
#   APPLE_TEAM_ID           the team the profiles belong to
#   MAS_BUILD_NUMBER        CFBundleVersion: must grow with every upload (the workflow's run number)
#   MAS_API_KEY_ID, MAS_API_ISSUER, MAS_API_KEYS_DIR (holding AuthKey_<id>.p8)   for --upload
#
# The DMG (package.sh) is not touched: this is a separate flavour of the same app.
set -euo pipefail
# shellcheck source=../env.sh
. "$(dirname "${BASH_SOURCE[0]}")/../env.sh"
MACOS_BUNDLE_ID=io.tangencylabs.solidcraft
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

SKIP_BUILD=0
ADHOC=0
UPLOAD=0
BUILD_ONLY=
while [ $# -gt 0 ]; do
  case "$1" in
    --skip-build) SKIP_BUILD=1; shift ;;
    --adhoc) ADHOC=1; shift ;;
    --upload) UPLOAD=1; shift ;;
    --build-only)
      BUILD_ONLY="${2:-}"
      if [ -z "$BUILD_ONLY" ]; then echo "--build-only needs a target" >&2; exit 2; fi
      shift 2 ;;
    -h | --help) sed -n '2,26p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
# Keep in sync with LSMinimumSystemVersion in Info.plist.in.
export MACOSX_DEPLOYMENT_TARGET=11.0
# build <target>...: the store flavour of the app, the CLI and the Quick Look extensions.
build() {
  local args=()
  for t in "$@"; do args+=(--target "$t"); done
  (cd "$ROOT" && cargo build --release --locked -p solidcraft -p solidcraft-cli -p solidcraft-quicklook --features solidcraft/mas "${args[@]}")
}
if [ -n "$BUILD_ONLY" ]; then
  if [ "$SKIP_BUILD" = 1 ] || [ "$ADHOC" = 1 ] || [ "$UPLOAD" = 1 ]; then
    echo "--build-only builds and stops: drop --skip-build, --adhoc and --upload" >&2; exit 2
  fi
  case "$BUILD_ONLY" in
    aarch64-apple-darwin | x86_64-apple-darwin) ;;
    *) echo "unknown --build-only target $BUILD_ONLY" >&2; exit 2 ;;
  esac
  echo "==> SolidCraft $VERSION for the Mac App Store ($BUILD_ONLY, build only)"
  build "$BUILD_ONLY"
  exit 0
fi
if [ "$ADHOC" = 1 ] && [ "$UPLOAD" = 1 ]; then
  echo "--adhoc builds nothing the store takes: drop --upload" >&2; exit 2
fi
if [ "$ADHOC" = 0 ]; then
  for v in MAS_APP_IDENTITY MAS_INSTALLER_IDENTITY MAS_PROFILES_DIR APPLE_TEAM_ID MAS_BUILD_NUMBER; do
    if [ -z "${!v:-}" ]; then echo "store signing needs $v (or pass --adhoc)" >&2; exit 2; fi
  done
fi
if [ "$UPLOAD" = 1 ]; then
  for v in MAS_API_KEY_ID MAS_API_ISSUER MAS_API_KEYS_DIR; do
    if [ -z "${!v:-}" ]; then echo "--upload needs $v" >&2; exit 2; fi
  done
fi

TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)
SHORT_VERSION="${VERSION%%-*}"
BUILD_NUMBER="${MAS_BUILD_NUMBER:-1}"
WORK="$CARGO_TARGET_DIR/mas-package"
APP="$WORK/SolidCraft.app"
PKG="$DIST/solidcraft-$VERSION-mas.pkg"
ADHOC_ZIP="$DIST/solidcraft-$VERSION-mas-adhoc.zip"

echo "==> SolidCraft $VERSION for the Mac App Store (build $BUILD_NUMBER)"
if [ "$SKIP_BUILD" = 0 ]; then build "${TARGETS[@]}"; fi

rm -rf "$WORK"
mkdir -p "$WORK/bin" "$DIST"
EXTENSIONS=(thumbnail preview)
for bin in solidcraft solidcraft-cli-bundle solidcraft-thumbnail-extension solidcraft-preview-extension; do
  inputs=()
  for t in "${TARGETS[@]}"; do inputs+=("$CARGO_TARGET_DIR/$t/release/$bin"); done
  # lipo skips a missing input without an error, which would ship a one-architecture app.
  for i in "${inputs[@]}"; do test -s "$i" || { echo "missing $i" >&2; exit 1; }; done
  lipo -create -output "$WORK/bin/$bin" "${inputs[@]}"
done
strip "$WORK/bin/solidcraft"

# ---- SolidCraft.app, laid out as package.sh lays out the DMG's ---------------------------------
echo "==> assembling $APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/Licenses"
cp "$WORK/bin/solidcraft" "$APP/Contents/MacOS/SolidCraft"
cp "$WORK/bin/solidcraft-cli-bundle" "$APP/Contents/MacOS/solidcraft-cli"
cp "$ROOT/assets/icons/app/macos/exports/Assets.car" "$APP/Contents/Resources/Assets.car"
cp "$ROOT/assets/icons/app/macos/exports/icon.icns" "$APP/Contents/Resources/SolidCraft.icns"
# The file types' document icons (CFBundleTypeIconFile and UTTypeIconFile in Info.plist).
for kind in part:Part assembly:Assembly drawing:Drawing drawing-template:DrawingTemplate; do
  cp "$ROOT/assets/icons/documents/macos/exports/${kind%%:*}.icns" "$APP/Contents/Resources/${kind#*:}.icns"
done
copy_docs "$APP/Contents/Resources/Licenses"
PLIST="$APP/Contents/Info.plist"
sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHORT_VERSION@/$SHORT_VERSION/g" "$ROOT/assets/platforms/macos/Info.plist.in" >"$PLIST"
# The same Alternate document declarations as the direct download (package.sh).
python3 "$SCRIPT_DIR/document-types.py" "$SCRIPT_DIR/plugin-importer-extensions.txt" "$PLIST"
# Every upload needs a higher build number than the last one for this version.
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $BUILD_NUMBER" "$PLIST"
# HTTPS and signatures only: exempt from export compliance, so App Store Connect doesn't ask.
/usr/libexec/PlistBuddy -c "Add :ITSAppUsesNonExemptEncryption bool false" "$PLIST"
plutil -lint "$PLIST"
printf 'APPL????' >"$APP/Contents/PkgInfo"
for ext in "${EXTENSIONS[@]}"; do
  name="$(tr '[:lower:]' '[:upper:]' <<<"${ext:0:1}")${ext:1}"
  appex="$APP/Contents/PlugIns/SolidCraft$name.appex"
  mkdir -p "$appex/Contents/MacOS"
  # App Store Connect requires an extension's CFBundleExecutable to match its bundle directory
  # name minus ".appex" (validation 409 on the first upload), so the store build names it that way.
  cp "$WORK/bin/solidcraft-$ext-extension" "$appex/Contents/MacOS/SolidCraft$name"
  sed -e "s/@VERSION@/$VERSION/g" -e "s/@SHORT_VERSION@/$SHORT_VERSION/g" \
    "$ROOT/assets/platforms/macos/${name}Extension.Info.plist.in" >"$appex/Contents/Info.plist"
  /usr/libexec/PlistBuddy -c "Set :CFBundleExecutable SolidCraft$name" "$appex/Contents/Info.plist"
  /usr/libexec/PlistBuddy -c "Set :CFBundleVersion $BUILD_NUMBER" "$appex/Contents/Info.plist"
  plutil -lint "$appex/Contents/Info.plist"
done

# ---- signing -----------------------------------------------------------------------------------
# entitlements_for <bundle id> <base plist> <out>: the base plus the identifiers the profile names.
entitlements_for() {
  cp "$2" "$3"
  if [ "$ADHOC" = 0 ]; then
    /usr/libexec/PlistBuddy -c "Add :com.apple.application-identifier string $APPLE_TEAM_ID.$1" "$3"
    /usr/libexec/PlistBuddy -c "Add :com.apple.developer.team-identifier string $APPLE_TEAM_ID" "$3"
  fi
}
# sign <path> <entitlements> [identifier]: the store identity, or ad-hoc with --adhoc. No hardened
# runtime: the store doesn't ask for it, and without it wasmtime's plugin code runs with no
# com.apple.security.cs.* exception.
sign() {
  local args=(--force --entitlements "$2")
  if [ "$ADHOC" = 1 ]; then args+=(--sign - --timestamp=none); else args+=(--sign "$MAS_APP_IDENTITY"); fi
  if [ -n "${3:-}" ]; then args+=(--identifier "$3"); fi
  codesign "${args[@]}" "$1"
}
# embed_profile <bundle> <bundle id>
embed_profile() {
  if [ "$ADHOC" = 1 ]; then return 0; fi
  local profile="$MAS_PROFILES_DIR/$2.provisionprofile"
  test -s "$profile" || { echo "no provisioning profile for $2 in $MAS_PROFILES_DIR" >&2; exit 1; }
  cp "$profile" "$1/Contents/embedded.provisionprofile"
}

# Nested code first: the bundle signature refuses an unsigned helper.
sign "$APP/Contents/MacOS/solidcraft-cli" "$SCRIPT_DIR/mas-helper-entitlements.plist" "$MACOS_BUNDLE_ID.cli"
for ext in "${EXTENSIONS[@]}"; do
  name="$(tr '[:lower:]' '[:upper:]' <<<"${ext:0:1}")${ext:1}"
  appex="$APP/Contents/PlugIns/SolidCraft$name.appex"
  embed_profile "$appex" "$MACOS_BUNDLE_ID.$ext"
  entitlements_for "$MACOS_BUNDLE_ID.$ext" "$SCRIPT_DIR/quicklook-entitlements.plist" "$WORK/$ext.entitlements"
  sign "$appex" "$WORK/$ext.entitlements"
done
embed_profile "$APP" "$MACOS_BUNDLE_ID"
entitlements_for "$MACOS_BUNDLE_ID" "$SCRIPT_DIR/mas-entitlements.plist" "$WORK/app.entitlements"
sign "$APP" "$WORK/app.entitlements"
codesign --verify --strict --deep --verbose=2 "$APP"
# Every executable must carry the sandbox, or App Store Connect refuses the build.
for code in "$APP" "$APP/Contents/MacOS/solidcraft-cli" "$APP"/Contents/PlugIns/*.appex; do
  info="$(codesign --display --entitlements - --xml "$code" 2>/dev/null)"
  grep -q 'com.apple.security.app-sandbox' <<<"$info" || { echo "$code is not sandboxed" >&2; exit 1; }
done
# A store-signed app (distribution certificate + App Store profile) can't launch outside the store:
# macOS kills it on start (exit 137). Only the ad-hoc build is run as a smoke test.
if [ "$ADHOC" = 1 ]; then "$APP/Contents/MacOS/SolidCraft" --version; fi

if [ "$ADHOC" = 1 ]; then
  rm -f "$ADHOC_ZIP"
  ditto -c -k --keepParent "$APP" "$ADHOC_ZIP"
  echo "==> done (ad-hoc, not for the store)"
  ls -lh "$ADHOC_ZIP"
  exit 0
fi

# ---- installer package -------------------------------------------------------------------------
echo "==> building $PKG"
rm -f "$PKG"
productbuild --component "$APP" /Applications --sign "$MAS_INSTALLER_IDENTITY" "$PKG"
pkgutil --check-signature "$PKG"

if [ "$UPLOAD" = 1 ]; then
  # altool finds AuthKey_<id>.p8 in API_PRIVATE_KEYS_DIR.
  export API_PRIVATE_KEYS_DIR="$MAS_API_KEYS_DIR"
  echo "==> validating $PKG with App Store Connect"
  xcrun altool --validate-app -f "$PKG" -t macos --apiKey "$MAS_API_KEY_ID" --apiIssuer "$MAS_API_ISSUER"
  echo "==> uploading $PKG"
  xcrun altool --upload-app -f "$PKG" -t macos --apiKey "$MAS_API_KEY_ID" --apiIssuer "$MAS_API_ISSUER"
fi
echo "==> done"
ls -lh "$PKG"
