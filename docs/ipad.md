# Native iPad app and TestFlight preparation

`apps/solidcraft-ios` runs the existing Rust modelling engine and egui interface directly
through UIKit's winit event loop and wgpu's Metal backend. It does not load a web page.
This is an early iPad prototype. The packaging scripts prepare a local archive and, with an
existing distribution identity and App Store provisioning profile, export an IPA for TestFlight.
Building or exporting does not upload the app or make it available to testers.

The vendored winit iOS backend observes UIKit scene notifications, attaches its window to the
current `UIWindowScene`, and retains disconnected windows for reattachment. The bundle declares
one scene. This is required by the iOS 27 SDK: the old application-only lifecycle traps before
showing a window. The host lays out controls inside egui’s native safe area, below the status
bar and above the home indicator. See Apple’s [scene lifecycle documentation](https://developer.apple.com/documentation/uikit/managing-your-app-s-life-cycle).
The Metal surface uses the full drawable window size on iOS, matching egui's input coordinates;
safe-area insets reduce only the UI content rectangle. Using winit's smaller safe-area
`inner_size` for the surface would stretch the rendered image and clip the bottom History row.

The host enables the tablet layout, Pencil mode and touchscreen navigation on first launch.
The iPad uses SolidCraft's existing ribbon, workspace switcher, category tabs and command
groups, together with the familiar Browser and History panels. Saved panel visibility and ribbon
customisations are respected. Application controls, tabs and navigation provide larger touch
targets. The shared ribbon keeps its command overflow and Sketch exit group; the existing
viewport OK/Cancel controls also appear at 48 points for tablet use. A folded ribbon stays open
between finger taps until a command starts, the active tab is tapped again or the user taps outside.
Group menus also stay open when the Pencil lifts, including with hover-follow enabled for a mouse
or trackpad. Ribbon labels are shown for tablet use without changing the saved desktop setting.

The header switches between Pencil and Finger input. In Pencil mode, a short finger tap near a
model edge adds it to the selection; tapping it again removes it. Touch edge picking uses a
14-point screen-space reach through the existing geometry picker. With no sketch tool active,
finger drags navigate rather than select. Finger navigation uses the existing camera handler.

With tablet layout enabled and a sketch tool active in a sketch, use Pencil or one finger to
draw or place tool points, even in Pencil mode. Use two fingers to pan and pinch to zoom.
Adding a second finger cancels only the current uncommitted finger gesture; points already
placed with the tool are kept. In Finger mode, fingers can also use drawing tools after a
Pencil has been used.

The native pointer adapter recognises
winit's explicit iOS Pencil signal, retains the source through release, and forwards pressure
and altitude when available. The typed Pencil stream owns the widget pointer even if a finger
touched first. A resting finger is ignored while the Pencil works; cancellation and focus loss
clear held contacts without producing an extra click. Pencil hardware behaviour still needs
testing on a physical iPad.
Settings are stored in the app sandbox. The existing recovery writer keeps copies after changes
and offers recoverable work on the next launch; iPad background termination still needs a
physical-device lifecycle test.

## Build and run in Simulator

Requires macOS, full Xcode with an installed iOS Simulator runtime, and the repository's Rust
toolchain. The build script puts rustup ahead of standalone Homebrew Rust so the iOS standard
libraries are found. Run from the repository root:

```sh
rustup target add --toolchain 1.99.1 aarch64-apple-ios-sim aarch64-apple-ios
IPAD_OUTPUT_DIR="$PWD/target/ipad/local-simulator" packaging/ios/build.sh simulator
xcrun simctl list devices available
xcrun simctl boot <your-shut-down-ipad-uuid>
xcrun simctl bootstatus <your-ipad-uuid> -b
xcrun simctl install <your-ipad-uuid> target/ipad/local-simulator/simulator/SolidCraft.app
xcrun simctl launch <your-ipad-uuid> io.solidcraft.ipad.dev
```

Append `--sample` to `simctl launch` to open the engine’s Sample Plate for a development
rendering check. Normal launches start with an empty design. Simulator clicks represent a
finger: with the fresh host's Pencil mode enabled, tap to select an edge or drag to navigate
when no sketch tool is active. Activate a sketch tool in a sketch to draw or place points with
simulated finger input; switching to Finger mode is not required. Real Pencil source/pressure
testing requires an iPad.

Choose an iPad Simulator explicitly; avoid changing someone else's booted device. Simulator and
device bundles use the `ci` profile, two jobs and reduced process priority by default. Archives
use `release`. The deployment target is iPadOS 17.0. Existing output bundles and archives are
never replaced: choose a fresh output directory or archive build number for another build.

`packaging/ios/build.sh device` produces an **unsigned** arm64 device bundle. It cannot be
installed directly on an iPad. A locally installed build needs separate device provisioning;
the distribution export below is for App Store Connect and TestFlight.

## Archive, sign and export for TestFlight

Use the repository's pinned Rust toolchain, selected full Xcode installation and a fresh build
number for each uploaded build. `CARGO_TARGET_DIR` is respected, including an external drive.
The scripts compile the existing Icon Composer master
`assets/icons/app/macos/source/SolidCraft.icon` with the selected SDK's `actool`; no parallel
artwork source is maintained. The app includes the BIZ UDPGothic font's existing OFL notice
and an unchanged copy of `THIRD-PARTY-LICENSES.txt` with the repository's font and library
license notices.

```sh
export CARGO_TARGET_DIR="/Volumes/YourBuildDrive/solidcraft-target"
export IPAD_VERSION="0.54.0"
export IPAD_BUILD_NUMBER="1"
packaging/ios/build.sh archive
```

The default result is
`$CARGO_TARGET_DIR/ipad/SolidCraft-0.54.0-1.xcarchive`, containing the unsigned iPad app and
its matching dSYM. Keep this archive for crash symbolication. The bundle records the selected
Xcode/SDK versions and OS build; checks compare the executable's arm64 architecture, iOS
platform, deployment target and SDK with its metadata and compare executable/dSYM UUIDs.
Validate each exported archive with App Store Connect before distributing it to testers.

| Environment variable | Default / purpose |
| --- | --- |
| `CARGO_TARGET_DIR` | Repository `target`; compiler artifacts can be kept on an external drive |
| `IPAD_OUTPUT_DIR` | `$CARGO_TARGET_DIR/ipad`; local bundle/archive output |
| `IPAD_BUNDLE_ID` | `com.solidcraft.app` for device/archive; `io.solidcraft.ipad.dev` for Simulator to preserve development data |
| `IPAD_VERSION` | Workspace version; three numeric components, without a prerelease suffix |
| `IPAD_BUILD_NUMBER` | `1`; increment before uploading another build |
| `IPAD_BUILD_PROFILE` | `release` for archive, `ci` otherwise |
| `CARGO_BUILD_JOBS` | `2` |
| `IPHONEOS_DEPLOYMENT_TARGET` | `17.0` |
| `DEVELOPER_DIR` | Xcode selected by the system; may select an installed full Xcode |

The owner supplies an **existing Apple Distribution certificate with its private key** in the
local keychain and a downloaded **App Store distribution provisioning profile** for the exact
bundle identifier. This flow does not create a certificate, key, team, device registration or
profile. Keep those local files outside the repository. Find the existing certificate SHA-1
with `security find-identity -v -p codesigning`, then:

```sh
export IPAD_TEAM_ID="<your-team-id>"
export IPAD_SIGNING_IDENTITY="<existing-distribution-certificate-sha1>"
packaging/ios/sign-export.sh \
  "$CARGO_TARGET_DIR/ipad/SolidCraft-0.54.0-1.xcarchive" \
  "/path/outside/repository/SolidCraft-AppStore.mobileprovision"
```

Signing operates on a copy and preserves the unsigned archive. The default output is beside
the archive with an `-export` suffix; override it with `IPAD_EXPORT_DIR`. It contains the signed
archive, exact `ExportOptions.plist`, entitlements and exported IPA under `ipa/`. The selected
profile is also installed into Xcode's local provisioning-profile directory. The script refuses
expired, wrong-team, wrong-app, wildcard, development, ad-hoc and enterprise profiles, and a
certificate not listed in the profile. It verifies the actual signing certificate and
entitlements before and after export.

Export uses `app-store-connect`, manual signing, `manageAppVersionAndBuildNumber=false` and
`testFlightInternalTestingOnly=false`, so it preserves the chosen versions and permits later
external TestFlight distribution. It never uses automatic provisioning or uploads. External
testing still requires App Store Connect metadata and Apple's beta review.

Upload is a separate, explicit owner action. Open the signed archive in Xcode Organizer, or
use the exported IPA with Transporter. With an **already configured** App Store Connect API
key, the command-line equivalent is:

```sh
xcrun altool --upload-app -f "/path/to/export/ipa/SolidCraft.ipa" \
  --apiKey "$ASC_KEY_ID" --apiIssuer "$ASC_ISSUER_ID"
```

Follow the selected Xcode's `xcrun altool --help` for local key discovery; do not put private
keys, passwords or provisioning profiles into the repository. Check App Store Connect
processing, export-compliance questions and beta review before assigning the build to testers.
The bundle deliberately has no encryption-exemption key until the final binary/dependency
audit determines the correct declaration.

The bundled privacy manifest declares no tracking. It declares customer-support text and
technical diagnostics for reports users choose to open and submit through GitHub. Published
reports are associated with the reporter's GitHub account; they serve app functionality.
The host excludes native HTTP/download paths and has no automatic diagnostic uploads.
The manifest also declares file timestamp access inside the app container (`C617.1`) and
elapsed-time measurement (`35F9.1`). Recheck these claims if the host gains services.
Apple TestFlight feedback and diagnostics are separate Apple services; see
[the iPad privacy notes](ipad-privacy.md) and Apple's
[required-reason API documentation](https://developer.apple.com/documentation/bundleresources/describing-use-of-required-reason-api).

Before widening beta access, test on a physical iPad: first launch, Pencil/finger switching,
palm rejection, edge selection and sketch finish/cancel; portrait/landscape and narrow windows;
save/reopen through Files, recovery after background termination and an update over existing
data. Check a device crash report against the archived dSYM. Simulator success does not establish
Pencil feel, device memory/performance or background recovery. Use copies of important designs
while evaluating this prototype. Packaging checks run without credentials:

```sh
python3 packaging/tests/ios_test.py
bash -n packaging/ios/build.sh packaging/ios/sign-export.sh
plutil -lint packaging/ios/Info.plist packaging/ios/PrivacyInfo.xcprivacy
```

The initial external beta uses the **iPad Beta Deutschland** TestFlight group, with individual
email invitations for testers in Germany and no public invitation link. This is an invitation
policy, not a TestFlight country geofence. Keep automatic tester notifications off while
preparing a build. Complete the beta description, feedback and review contacts, privacy URL
and build-specific testing notes, then submit that build for Apple's external beta review.
Send invitations only after approval and the owner's device smoke test. No App Store release
is needed for this closed beta. Interested testers can contact the owner for an invitation.

## Files and current limits

Open, Save As, import and export use an in-app picker over the sandbox's **Documents** folder.
The folder is exposed as **Files → On My iPad → SolidCraft**, with Finder file sharing enabled
through Apple’s [document sharing keys](https://developer.apple.com/documentation/fileprovider).
Add external files there first. Existing open designs can be saved normally; Save As requires
a new name and rejects paths and existing directory entries, including symbolic links.
The picker lists up to 512 directory entries and does not traverse subfolders.

This first host does **not** implement `UIDocumentPicker`, direct access to other Files providers,
share sheets, system picture/text clipboard integration, automatic provisioning, Apple Pencil hover or
squeeze, or a complete iPad lifecycle integration. Desktop subprocess agents, native plugins and
the Wasmtime JIT are unavailable. The host supplies no updater, agent HTTP, ticket HTTP, secret
storage or usage-statistics service. Native plugin execution follows the engine's existing
unsupported-platform errors; ordinary modelling and file formats remain shared.

Desktop builds retain their original clipboard and plugin runtime. The iPad-specific dependency
gates also use standard Rust backtraces in place of the desktop symbol-index helper, whose
`backtrace` dependency currently references dyld functions missing from iOS `libc`.

## Development verification

The local Simulator build was checked with Rust 1.99.1, Xcode's iOS 27.2 SDK and an iOS 27.0
iPad Pro 13-inch (M5) Simulator. The app launched as a native UIKit process and rendered the
engine's Sample Plate using Metal GPU tessellation. Eight pointer/file unit tests and twenty
shared-UI integration tests passed as native iOS test executables in that Simulator. They cover
Pencil source tracking, hostile input and file names, tablet actions, 48-point touch targets,
320-point-wide headers, document/view actions, and saved panel visibility in both tablet and
desktop layouts. Input scenarios cover both finger/Pencil arrival orders, palm cancellation,
native finger cancellation, drawing after switching to Finger mode, 14-point edge selection,
multi-edge toggling, and rejection of drags, cancelled touches and multi-finger selection taps.
Ribbon checks cover the shared sketch creation/finish/cancel flow, undo/redo, layout bounds at
1280×720, 1024×768, 768×1024 and 800×600, folded menus across finger lifts and Pencil group menus
with mouse hover-follow enabled. Finger taps on the navigation controls also work with Pencil
mode enabled, in both portrait and landscape layouts.

Review regressions also cover bundled fonts across all eight interface languages, cancelled
3D brush strokes, a fresh Pencil contact after cancellation, joint and dimension-label touch
picking, empty-space circular pattern centres, and tablet plugin split-button target sizes.

Targeted iOS Clippy (`-p solidcraft-ios --all-targets -- -D warnings`) passed. Repository
formatting, catalog/list ordering, crate layers, UI container checks, shell syntax and bundle
property-list validation also passed; the UI container checker retained its existing advisory
tooltip messages. The Simulator bundle passed strict ad-hoc signature verification.

The updated app was installed without clearing its data. The open Sample Plate was saved and
reopened through the sandbox picker. Simulator finger taps visibly selected the boss's outer
rim and added its inner rim, with both edges highlighted. The native runtime reported Metal
GPU tessellation ready.

Switching from the running app to Settings and back preserved the native process and rendered
model, with the status bar still outside the CAD controls. The complete History row was visible
above the bottom safe area on both cold launch and return from Settings. Preferences were written to the
app container's `Library/Application Support/SolidCraft/app.ron`; recovery files were present
under the adjacent `recovery` directory. Scene activation publishes the visible-window event
after `Resumed`, when UIKit can supply the key window's safe-area insets.

These are Simulator and programmatic UI checks. They do not establish physical Pencil feel,
device performance, external-keyboard behaviour, or signing on a real iPad.
