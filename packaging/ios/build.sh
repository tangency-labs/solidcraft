#!/bin/bash
# Local, unsigned development bundle. This does not publish or install on a real device.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
mode=${1:-simulator}
case "$mode" in
    simulator) target=aarch64-apple-ios-sim; sdk=iphonesimulator ;;
    device) target=aarch64-apple-ios; sdk=iphoneos ;;
    *) printf 'Usage: %s [simulator|device]\n' "$0" >&2; exit 2 ;;
esac
# Homebrew's standalone cargo/rustc cannot see rustup's installed iOS standard libraries.
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
export CARGO_TARGET_DIR="$repo/target"
export IPHONEOS_DEPLOYMENT_TARGET=17.0
export SDKROOT
SDKROOT=$(xcrun --sdk "$sdk" --show-sdk-path)
profile=${IPAD_BUILD_PROFILE:-ci}
nice -n 10 cargo build -p solidcraft-ios --target "$target" --profile "$profile" -j "${CARGO_BUILD_JOBS:-2}"
bin_profile=$profile
if [[ "$profile" == dev ]]; then bin_profile=debug; fi
bundle="$CARGO_TARGET_DIR/ipad/$mode/SolidCraft.app"
mkdir -p "$bundle"
cp "$CARGO_TARGET_DIR/$target/$bin_profile/solidcraft-ios" "$bundle/solidcraft-ios"
cp packaging/ios/Info.plist "$bundle/Info.plist"
version=$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $version" "$bundle/Info.plist"
if [[ "$mode" == simulator ]]; then
    # Ad-hoc signing is sufficient in Simulator. Device signing needs the owner's team/profile.
    codesign --force --sign - "$bundle"
fi
plutil -lint "$bundle/Info.plist"
printf '%s\n' "$bundle"
