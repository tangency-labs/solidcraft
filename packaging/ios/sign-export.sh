#!/bin/bash
# Sign a copy with an existing App Store profile and identity, then export locally. No upload.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
if [[ $# != 2 ]]; then
    printf 'Usage: IPAD_TEAM_ID=... IPAD_SIGNING_IDENTITY=<certificate SHA-1> %s ARCHIVE PROFILE\n' "$0" >&2
    exit 2
fi
archive=$(cd "$1" && pwd)
profile=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
: "${IPAD_TEAM_ID:?Set the existing Apple Developer team}"
: "${IPAD_SIGNING_IDENTITY:?Set the existing Apple Distribution certificate SHA-1}"
output=${IPAD_EXPORT_DIR:-${archive%.xcarchive}-export}
if [[ -e "$output" ]]; then printf 'Export output already exists: %s\n' "$output" >&2; exit 1; fi
mkdir -p "$(dirname "$output")"
stage=$(mktemp -d "$(dirname "$output")/.export.XXXXXX")
trap 'rm -rf "$stage"' EXIT
ditto "$archive" "$stage/SolidCraft.xcarchive"
signed="$stage/SolidCraft.xcarchive"
profile_uuid=$(python3 "$repo/packaging/ios/package.py" signing-files "$signed" "$profile" "$IPAD_TEAM_ID" "$IPAD_SIGNING_IDENTITY" "$stage")
# Xcode resolves the explicitly selected UUID from its local installed profiles.
profiles="$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"
mkdir -p "$profiles"
if [[ ! "$profile" -ef "$profiles/$profile_uuid.mobileprovision" ]]; then
    cp "$profile" "$profiles/$profile_uuid.mobileprovision"
fi
app="$signed/Products/Applications/SolidCraft.app"
cp "$profile" "$app/embedded.mobileprovision"
codesign --force --sign "$IPAD_SIGNING_IDENTITY" --entitlements "$stage/Entitlements.plist" --generate-entitlement-der "$app"
python3 "$repo/packaging/ios/package.py" verify-signed "$app" "$IPAD_TEAM_ID" "$IPAD_SIGNING_IDENTITY"
xcodebuild -exportArchive -archivePath "$signed" -exportPath "$stage/ipa" -exportOptionsPlist "$stage/ExportOptions.plist"
ipas=("$stage/ipa/"*.ipa)
if [[ ${#ipas[@]} != 1 || ! -f "${ipas[0]}" ]]; then printf 'Expected exactly one exported IPA\n' >&2; exit 1; fi
ditto -x -k "${ipas[0]}" "$stage/verify"
python3 "$repo/packaging/ios/package.py" verify-signed "$stage/verify/Payload/SolidCraft.app" "$IPAD_TEAM_ID" "$IPAD_SIGNING_IDENTITY"
python3 -c 'import plistlib,sys; a,b=[plistlib.load(open(p,"rb")) for p in sys.argv[1:]]; keys=("CFBundleIdentifier","CFBundleVersion","CFBundleShortVersionString"); assert all(a[k]==b[k] for k in keys), "Export changed bundle versions"' \
    "$app/Info.plist" "$stage/verify/Payload/SolidCraft.app/Info.plist"
rm -rf "$stage/verify"
mv "$stage" "$output"
trap - EXIT
printf '%s\n' "$output"
