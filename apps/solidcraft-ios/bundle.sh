#!/usr/bin/env bash
# SPIKE: wrap the solidcraft-ios binary in an iPad .app bundle. Usage: bundle.sh <binary> <out.app> <sdk: iphoneos|iphonesimulator>
set -euo pipefail
BIN="$1"; APP="$2"; SDK="$3"
rm -rf "$APP"; mkdir -p "$APP"
cp "$BIN" "$APP/SolidCraft"
ICON=assets/icons/app/linux/exports/hicolor/128x128/apps/io.tangencylabs.solidcraft.png
[ -f "$ICON" ] && cp "$ICON" "$APP/AppIcon60x60@2x.png" || true
SDKVER=$(xcrun --sdk "$SDK" --show-sdk-version)
PLATFORM=$([ "$SDK" = iphoneos ] && echo iPhoneOS || echo iPhoneSimulator)
cat >"$APP/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>io.tangencylabs.solidcraft</string>
  <key>CFBundleName</key><string>SolidCraft</string>
  <key>CFBundleDisplayName</key><string>SolidCraft</string>
  <key>CFBundleExecutable</key><string>SolidCraft</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${SOLIDCRAFT_VERSION:-0.0.1}</string>
  <key>CFBundleVersion</key><string>${BUILD_NUMBER:-1}</string>
  <key>CFBundleSupportedPlatforms</key><array><string>${PLATFORM}</string></array>
  <key>DTPlatformName</key><string>${SDK}</string>
  <key>DTSDKName</key><string>${SDK}${SDKVER}</string>
  <key>MinimumOSVersion</key><string>17.0</string>
  <key>UIDeviceFamily</key><array><integer>2</integer></array>
  <key>UIRequiredDeviceCapabilities</key><array><string>arm64</string><string>metal</string></array>
  <key>UILaunchScreen</key><dict/>
  <key>UIRequiresFullScreen</key><false/>
  <key>UIStatusBarHidden</key><true/>
  <key>UISupportedInterfaceOrientations~ipad</key><array>
    <string>UIInterfaceOrientationLandscapeLeft</string><string>UIInterfaceOrientationLandscapeRight</string>
    <string>UIInterfaceOrientationPortrait</string><string>UIInterfaceOrientationPortraitUpsideDown</string></array>
  <key>ITSAppUsesNonExemptEncryption</key><false/>
</dict></plist>
PLIST
plutil -lint "$APP/Info.plist"
