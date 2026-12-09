#!/bin/bash
# Build a local iPad bundle or an unsigned archive; never sign for distribution or upload.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
cd "$repo"
mode=${1:-simulator}
case "$mode" in
    simulator) target=aarch64-apple-ios-sim; sdk=iphonesimulator; default_profile=ci; default_id=io.solidcraft.ipad.dev ;;
    uitest) target=aarch64-apple-ios-sim; sdk=iphonesimulator; default_profile=ci; default_id=io.solidcraft.ipad.uitest ;;
    device) target=aarch64-apple-ios; sdk=iphoneos; default_profile=ci; default_id=com.solidcraft.app ;;
    archive) target=aarch64-apple-ios; sdk=iphoneos; default_profile=release; default_id=com.solidcraft.app ;;
    *) printf 'Usage: %s [simulator|uitest|device|archive]\n' "$0" >&2; exit 2 ;;
esac
# Downloadable plugins are excluded from the first device beta. The engine also
# rejects this feature for device targets, including direct Cargo builds.
development_plugins=${IPAD_DEVELOPMENT_PLUGINS:-0}
case "$development_plugins:$mode" in
    0:*) ;;
    1:simulator|1:uitest) ;;
    1:*) printf 'Development plugins are available only in Simulator builds\n' >&2; exit 2 ;;
    *) printf 'IPAD_DEVELOPMENT_PLUGINS must be 0 or 1\n' >&2; exit 2 ;;
esac
# Homebrew's standalone cargo/rustc cannot see rustup's installed iOS standard libraries.
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo/target}"
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-17.0}"
mkdir -p "$CARGO_TARGET_DIR"
CARGO_TARGET_DIR=$(cd "$CARGO_TARGET_DIR" && pwd)
export SDKROOT
SDKROOT=$(xcrun --sdk "$sdk" --show-sdk-path)
profile=${IPAD_BUILD_PROFILE:-$default_profile}
bundle_id=${IPAD_BUNDLE_ID:-$default_id}
if [[ "$sdk" == iphonesimulator ]]; then
    export SOLIDCRAFT_IOS_SIMULATOR_BUNDLE_ID="$bundle_id"
fi
version=${IPAD_VERSION:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n 1)}
build=${IPAD_BUILD_NUMBER:-1}
output=${IPAD_OUTPUT_DIR:-$CARGO_TARGET_DIR/ipad}
python3 packaging/ios/package.py versions "$bundle_id" "$version" "$build" "$IPHONEOS_DEPLOYMENT_TARGET"
mkdir -p "$output"
output=$(cd "$output" && pwd)
if [[ "$mode" == archive ]]; then
    result="$output/SolidCraft-$version-$build.xcarchive"
else
    mkdir -p "$output/$mode"
    result="$output/$mode/SolidCraft.app"
fi
if [[ -e "$result" ]]; then
    printf 'Output already exists; choose a fresh IPAD_OUTPUT_DIR or build number: %s\n' "$result" >&2
    exit 1
fi
stage=$(mktemp -d "$output/.package.XXXXXX")
trap 'rm -rf "$stage"' EXIT
cargo_args=(--locked -p solidcraft-ios --target "$target" --profile "$profile" -j "${CARGO_BUILD_JOBS:-2}")
if [[ "$development_plugins" == 1 ]]; then
    cargo_args+=(--features ios-development-plugins)
fi
if [[ "$mode" == uitest ]]; then
    [[ "$bundle_id" == io.solidcraft.ipad.uitest ]] || { printf 'UI tests require the isolated io.solidcraft.ipad.uitest bundle ID\n' >&2; exit 1; }
    cargo_args+=(--features ui-tests)
fi
nice -n 10 cargo build "${cargo_args[@]}"
bin_profile=$profile
if [[ "$profile" == dev ]]; then bin_profile=debug; fi
binary="$CARGO_TARGET_DIR/$target/$bin_profile/solidcraft-ios"
bundle="$stage/SolidCraft.app"
mkdir -p "$bundle" "$stage/icons"
cp "$binary" "$bundle/solidcraft-ios"
xcrun actool assets/icons/app/macos/source/SolidCraft.icon \
    --compile "$stage/icons" --platform "$sdk" --minimum-deployment-target "$IPHONEOS_DEPLOYMENT_TARGET" \
    --target-device ipad --app-icon SolidCraft --output-partial-info-plist "$stage/icon-info.plist" \
    --output-format human-readable-text
cp "$stage/icons/Assets.car" "$bundle/Assets.car"
for icon in "$stage/icons/"*.png; do
    [[ ! -f "$icon" ]] || cp "$icon" "$bundle/"
done
cp packaging/ios/PrivacyInfo.xcprivacy "$bundle/PrivacyInfo.xcprivacy"
cp assets/fonts/biz-udp-gothic/OFL.txt "$bundle/BIZ-UDPGothic-OFL.txt"
cp THIRD-PARTY-LICENSES.txt "$bundle/THIRD-PARTY-LICENSES.txt"
python3 packaging/ios/package.py bundle "$bundle" "$stage/icon-info.plist" "$sdk" "$bundle_id" "$version" "$build" "$IPHONEOS_DEPLOYMENT_TARGET"
if [[ "$sdk" == iphonesimulator ]]; then
    python3 packaging/ios/package.py sign-simulator "$bundle"
fi
python3 packaging/ios/package.py verify "$bundle" "$sdk"
if [[ "$mode" == archive ]]; then
    archive="$stage/SolidCraft.xcarchive"
    mkdir -p "$archive/Products/Applications" "$archive/dSYMs"
    xcrun dsymutil "$binary" -o "$archive/dSYMs/solidcraft-ios.dSYM"
    mv "$bundle" "$archive/Products/Applications/SolidCraft.app"
    python3 packaging/ios/package.py archive "$archive"
    mv "$archive" "$result"
else
    mv "$bundle" "$result"
fi
printf '%s\n' "$result"
