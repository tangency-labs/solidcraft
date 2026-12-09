# Native iPad app and TestFlight preparation

`apps/solidcraft-ios` runs the existing Rust modelling engine and egui interface directly
through UIKit's winit event loop and wgpu's Metal backend. It does not load a web page.
This is an early iPad prototype. The packaging scripts prepare a local archive and, with an
existing distribution identity and App Store provisioning profile, export an IPA for TestFlight.
Building or exporting does not upload the app or make it available to testers.

The vendored winit iOS backend keeps a separate `UIWindowScene`, eframe app, egui context,
input state and Metal renderer for each native window. **File → New Window** requests a new
scene. Preferences and recovery use the persistent scene identifier encoded without collisions.
Backgrounding or temporarily disconnecting one scene does not close its documents or suspend
another scene. The host hides the native status bar and lays out controls inside UIKit's
remaining safe area, above the home indicator. See Apple's [scene lifecycle documentation](https://developer.apple.com/documentation/uikit/managing-your-app-s-life-cycle).
The Metal surface uses the full drawable window size on iOS, matching egui's input coordinates;
safe-area insets reduce only the UI content rectangle. Using winit's smaller safe-area
`inner_size` for the surface would stretch the rendered image and clip the bottom History row.

The host selects the shared Touch host and enables tablet layout, Pencil mode and touchscreen
navigation on first launch. The tablet shell follows the [iPad wireframes](https://claude.ai/artifact/GqCuwqVPCEwVUeDZFUz188)
and the [maintainer discussion](https://github.com/tangency-labs/solidcraft/pull/25639#issuecomment-7485420430).
A floating document card replaces the full-width desktop app bar and ribbon; the model viewport
extends behind it to the top safe-area edge. A scrollable side rail reads
its sections, pinned commands, variants and availability from the shared CommandCatalog module.
Commands form quiet grouped lists with thin grey separators and touch targets of at least 48 points. Opening a section
shows all of its commands as full-width rows, without a separate pin-button column. The
section resets when its contextual tab or document changes. Existing ribbon customisation
still supplies the overview's command choices.

A small blue dot at the trailing edge marks commands that apply to the current selection,
matching the wireframe's selection view (an edge marks Fillet and Chamfer; a face marks face
tools). The shared catalog derives `Hints::selection_applicable` from the engine's existing
`CommandSpec::for_selection` contract and refreshes it when selection changes. The same row
painter handles the overview and expanded sections, reserves the marker's space even when
absent, suppresses it for disabled/busy actions and exposes its meaning to VoiceOver. It does
not change command order, availability, activation or the current-tool highlight.

The top card contains flat Home, document-title and workspace dropdowns, Search and Menu controls,
with thin vertical separators. The workspace label uses the accent colour; a quiet SolidCraft
mark sits beside the card when space permits. Undo and Redo share a separate card at the far right,
beside the existing orientation control, and are always available in Menu. Portrait layouts move
the document card left and elide long titles without shrinking the 48-point touch targets. Only
the actual cards intercept touches, leaving the model between them interactive. File sheets use
the existing save, import, export, share and document-switching actions. Browser and History have
corner buttons and continue to display their existing real panel contents. A fresh installation
starts with these panels closed, leaving room for the model. Existing saved panel visibility is
respected. Docked panels begin below the tucked tool handle, so the handle cannot intercept taps
on their rows. This inset applies only to panel placement; the model keeps its full render domain.
The floating header stays below tool and settings windows. View controls continue to use the
shared navigation bar and camera handler.

Menu and Preferences → Layout offer **Tools on right** and **Automatically hide tools**. While
a tool or feature editor is running, the rail can tuck into its tab. Tap the tab to reopen it;
finishing or cancelling restores the previous state. The rail also tucks while Browser or History
is open, so it cannot cover their controls. Sections scroll at full touch size in portrait and
when the software keyboard leaves less room. Feature editors retain their shared fixed placement,
native text/number entry and 48-point confirmation controls. Model-anchored tool cards and the
wireframe's animated edge effects are not part of this first implementation.

The shared `ui_kit::touch` components follow the [component board](https://claude.ai/artifact/GqCuwqVPCEwVUeDZFUz188#play-ec43105d198e):
20-point card radii, 16-point bar radii, 12-point controls/sections and 8-point rows; three
button hierarchies, selected icon buttons, switches, segmented choices, bounded steppers,
text/search fields, a 52-point icon column, circular corner buttons and vertical edge tabs.
Menu offers **Labels / Icons only**. All controls retain at least 48-point touch targets,
including the visual 50 × 30 switch. Narrow steppers put the value above their two buttons.
The host scopes the metrics to the existing shared form builders; desktop metrics are restored
on leaving the scope. Command search uses the same native field with a visible Clear control.
The live gallery demonstrates every component, including both selected and disabled states.
Thin grey row separators remain the owner's requested variation from the component board.
Changing row highlighting in the shared component updates the rail and sheets together. The shell does not
introduce a parallel command table, geometry picker or camera path. Desktop layout remains
unchanged when tablet layout is off. This prototype remains iPad-only; no iPhone support or
App Store upload is enabled by building it.
The same controls support the built-in **Light** (white) and **Dark** themes, selected under
Menu → Preferences → Appearance. Both use the shared theme tokens for surfaces, text, disabled
states and thin grey separators; the command layout and touch targets are identical. Switching
both ways was checked in the native iPad Pro Simulator and captured with the same sample design.

Touch lists accept the first drag without requiring a previous finger tap to detect a touchscreen;
this also supports the pointer events used by Pencil input.

Menu switches between Pencil and Finger input. In Pencil mode, a short finger tap near a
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
The Germany-only beta declares `ITSAppUsesNonExemptEncryption = NO` on the documentation
assessment below. This does not mean the app has no encryption or uses only Apple's TLS stack.

The bundled privacy manifest declares no tracking. It declares other user content, photos/videos
and user identifiers for optional API requests, plus customer-support text and technical
diagnostics for reports users choose to open and submit through GitHub. These categories are
linked to identity and used for app functionality: an API key can associate a request with
the provider account, and a published report with the reporter's GitHub account.
The host has no automatic diagnostic uploads. Optional API assistants use a native HTTP/TLS
transport to contact the endpoint configured by the user; conversation content and approved
tool results can leave the device through that connection. API keys are stored in the iOS
Keychain. Desktop updater, ticket transport and usage services are not started by this host.
The manifest also declares file metadata access inside the app container (`C617.1`), metadata
of files explicitly selected through Files (`3B52.1`), and elapsed-time measurement (`35F9.1`).
The iOS assistant requires endpoint-specific consent before model listings, connection tests
or conversation requests. Existing configurations default to no consent. Changing the endpoint
requires new consent, and settings allow withdrawal. An arbitrary user-selected endpoint may
retain requests; this manifest does not assume zero retention or anonymous requests.
Apple TestFlight feedback and diagnostics are separate Apple services; see
[the iPad privacy notes](ipad-privacy.md) and Apple's
[required-reason API documentation](https://developer.apple.com/documentation/bundleresources/describing-use-of-required-reason-api).

### Encryption assessment

Audited on 2026-12-04 for the closed beta invited only in Germany:

| Component | Cryptography used |
| --- | --- |
| Native API client | `ureq` with `rustls`/`ring`, standard TLS 1.2/1.3, Apple platform certificate verification. This is third-party TLS, not `URLSession`. |
| API credentials | Apple's Keychain services. No keys in preferences or diagnostics. |
| Design provenance | Ed25519/COSE and OpenPGP signature verification in `solidcraft-io`; authenticity/integrity, not document encryption. |
| Design containers | ZIP with deflate only; no encrypted ZIP creation. |
| Downloadable plugins | Disabled on device, including installation and all execution entry points. |

No proprietary or unpublished encryption algorithm was identified in these application paths.
For Apple's questionnaire, answer that encryption **is used**, including standard algorithms
outside Apple's operating system. Apple's [documentation table](https://developer.apple.com/help/app-store-connect/reference/app-information/export-compliance-documentation-for-encryption/)
requires a French declaration for that category only for App Store distribution in France;
this beta is not distributed there. On that scope, the bundle uses Apple's documentation-exempt
`NO` value, as defined in [its encryption declaration guidance](https://developer.apple.com/documentation/Security/complying-with-encryption-export-regulations).
Do not describe the app as encryption-free, claim that Apple approved this assessment, or add
an invented export-compliance code. No CCATS or other government classification was obtained
in this preparation. Apple documentation exemption does not itself determine separate BIS
classification or reporting obligations; retain the inventory when following the
[BIS encryption analysis](https://www.bis.gov/learn-support/encryption-controls).
Reassess before expanding countries, enabling plugins or adding cryptographic functionality.

### Prepared App Store Connect privacy answers

The following answers and the existing branch privacy URL were saved as an **unpublished
App Store Connect draft** on 2026-12-04. No build was uploaded or submitted and no tester
notifications were sent. Publish the matching updated privacy page and privacy answers only
as part of the owner's authorized submission step; local manifest changes alone do not
publish App Store metadata.

| Question | Answer for this beta |
| --- | --- |
| Data collected | Yes: the optional configured API provider and user-initiated support reports can retain submitted data. |
| User Content | Other User Content; Photos or Videos; Customer Support. |
| Identifiers | User ID: API authentication can link requests to the provider account. |
| Diagnostics | Other Diagnostic Data in user-initiated issue reports. |
| Purpose, for each category | App Functionality. |
| Linked to the user's identity | Yes, for each category; do not assume provider anonymization. |
| Tracking | No, for each category; no tracking domains or advertising SDK. |
| Beta feedback and review contacts | Reuse the owner's contacts already configured in App Store Connect. Keep private review contact details outside the source repository. |

Apple's separate TestFlight crash/feedback service is described in the privacy policy; it is
not an app analytics SDK. Local-only designs, Keychain storage, clipboard actions and file
metadata are not automatic developer uploads. The declaration follows Apple's
[privacy data definitions](https://developer.apple.com/app-store/app-privacy-details/).
The in-app and App Store privacy links must point to the published version of
[`ipad-privacy.md`](ipad-privacy.md) that matches the submitted source commit.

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

Simulator builds embed their application identifier and private Keychain group in the
Mach-O `__TEXT,__entitlements` and `__TEXT,__ents_der` sections, matching Xcode. The iOS
host's build script generates both using `package.py simulator-entitlements`. Packaging
passes its selected bundle ID through `SOLIDCRAFT_IOS_SIMULATOR_BUNDLE_ID`;
direct API-test builds use `io.solidcraft.ipad.securitytests` for that variable.
`package.py sign-simulator` verifies both embedded payloads against the bundle metadata,
then applies an ad-hoc host signature with no iOS entitlements. Putting iOS entitlements
in that macOS signature prevents the Simulator process from launching.

The local `LOCAL00000` prefix is only for Simulator builds, not a distribution team or
profile. Development, UIKit and API-test bundles do not share their credentials. Device
exports continue to use the application identifier authorized by the existing Apple
profile. Apple's [Keychain access-group documentation](https://developer.apple.com/documentation/security/ksecattraccessgroup)
explains the default group derived from that identifier; the
[Rust entitlement embedding documentation](https://docs.rs/embed_entitlements/latest/embed_entitlements/)
explains the Simulator-specific section layout. This build uses Xcode's linker and DER tool
directly, without adding that crate as a dependency.

The initial external beta uses the **iPad Beta Deutschland** TestFlight group, with individual
email invitations for testers in Germany and no public invitation link. This is an invitation
policy, not a TestFlight country geofence. Keep automatic tester notifications off while
preparing a build. Complete the beta description, feedback and review contacts, privacy URL
and build-specific testing notes, then submit that build for Apple's external beta review.
Send invitations only after approval and the owner's device smoke test. No App Store release
is needed for this closed beta. Interested testers can contact the owner for an invitation.

## Native integration and remaining platform limits

Open and import use `UIDocumentPickerViewController` to select one regular file from Files,
iCloud Drive or another installed provider. Imports are copies kept in SolidCraft's private
`Library/Application Support/SolidCraft/Documents` directory;
ordinary Save updates that copy. The app does not open a provider's document for in-place editing
or import a folder. Save As first asks for a file name. Save As and format exports complete an
atomic local write before presenting the native Files destination picker. A design adopts its
new saved state only after the provider acknowledges the export. Cancelling preserves the live
document's previous path and dirty state. New modelling/file commands wait while the provider
is open; completion is matched to its original session and document, including a background tab.
Exports with companion assets include the contents of their private staging folder.
Review markups are not supported by this iPad host: Files imports select a single document,
not its separate `.sc.markups.json` review file. Markup commands report this limitation before
creating or changing notes. Keep the original desktop design and its review file together;
review notes do not accompany an iPad import or shared design copy.

**File → Share Design Copy…** creates a self-contained `.sc` snapshot on a worker and presents the system
share sheet. It does not rename, mark saved or change the current design. The temporary file
survives until the share operation completes, then its private staging directory is removed.
Each picker and share sheet is attached to the
scene that requested it. The system text and image clipboard is read only after an explicit
paste action. A native, system-localized Paste control above the software keyboard makes text
paste available without a hardware keyboard. It preserves the focused field and routes the
action to that field's scene. The app's Documents folder also remains available through
Files/Finder sharing.

Pencil hover supplies preselection without a press. Double-tap and completed squeeze gestures
respect the user's configured Pencil action: eraser switches the sketch Trim/Brush eraser,
previous-tool switches the last two tools, and palette opens the existing command palette.
Text editing, in-progress contacts and unfinished tool points prevent accidental tool changes.
Unsupported Pencil hardware simply supplies no such events. AccessKit exposes native UIKit
accessibility elements and actions for the shared controls. The vendored iOS adapter keeps
each element's container consistent with the filtered child list exposed to UIKit, and egui
reports clipped container bounds even for controls placed at absolute positions. Both the
legacy hit-test selector and UIKit's public iOS 18+ event-taking selector use that same tree.
Clickable dialog containers keep their independently actionable children exposed. Footer
commands retain button semantics, including when keyboard navigation highlights them;
highlighting does not turn an OK or Cancel command into an on/off switch.

An asynchronous checkpoint captures active and background tabs when a scene backgrounds or
disconnects, with a finite UIKit background-task lease. Recovery keeps existing saver identities,
restores them to the correct document after tab switches, and also offers orphaned drafts from
older/discarded scenes and the original single-window release. OS termination before a write
finishes remains a physical-device validation case; no application can guarantee completion
once iPadOS has exhausted its background time.

Downloadable plugins are disabled in regular Simulator, device and TestFlight builds.
Installation, direct-path inspection, saved enabled packages, importers, listeners and plugin
screens cannot bypass this policy. Existing plugin files are preserved. For local Simulator
development only, `IPAD_DEVELOPMENT_PLUGINS=1 packaging/ios/build.sh simulator` enables the
`ios-development-plugins` feature. Packaging rejects it for device/archive, and the engine
also rejects device compilation with that feature. The beta contains no hidden enable switch.
This exclusion is necessary while the requirements of Apple's
[guidelines 2.5.2 and 4.7](https://developer.apple.com/app-store/review/guidelines/) remain unresolved.

Opted-in Simulator WebAssembly component plugins use Wasmtime's Pulley interpreter. Executable native
JIT pages, Winch fallback and native tiering are never selected. Existing transaction, permission,
fuel, memory and file limits still apply. Desktop builds retain their original runtime. API
assistants use the native HTTP transport, with certificate validation for HTTPS, and iOS Keychain;
their MCP tools run in-process through
the existing conversation approval/undo gate. The iOS host supplies that server through the
shared UI's optional transport hook, keeping the server dependency outside the UI crate.
Desktop ACP subprocess executables cannot run
on iPadOS. Automatic provisioning, desktop updater and ticket/usage services remain outside
the native host. Nothing in this work uploads an app to Apple.

The iPad-specific dependency gates also use standard Rust backtraces in place of the desktop
symbol-index helper, whose `backtrace` dependency references dyld functions missing from iOS `libc`.

## Development verification

### UIKit UI automation with XCTest

`packaging/ios/uitests/SolidCraftUITests.xcodeproj` is an XCTest UI-test target. It starts
the native app through `XCUIApplication` and sends real iOS taps, drags and orientation
changes through `XCUIAutomation`. System keyboard and semantic-control checks use UIKit accessibility. Canvas geometry and
visible text are also checked with Apple's Vision OCR and screenshots. They do not
call the engine, inject egui input frames or read private application state.

Build the separate Simulator test app, then run it on an explicitly selected, booted iPad:

```sh
IPAD_OUTPUT_DIR="$PWD/target/ipad/uikit-app" packaging/ios/build.sh uitest
packaging/ios/uitests/run.sh --simulator <booted-ipad-uuid> \
  --app "$PWD/target/ipad/uikit-app/uitest/SolidCraft.app"
```

The software-keyboard cases require a visible docked keyboard. In Device Hub, select the
test iPad and use **Device > Keyboard** to turn off **Simulate Hardware Keyboard**, or show
the software keyboard when hardware emulation is enabled. The tests check keyboard bounds
and hittable keys; an offscreen accessibility preview does not count as a visible keyboard.

The build requires a new output directory, just like the normal local bundle builder.
`uitest` enables the otherwise disabled `ui-tests` Cargo feature and uses
`io.solidcraft.ipad.uitest`. Each XCTest supplies a unique `--ui-test-run` ID. Preferences,
documents and recovery are then stored under that run's own sandbox directory. A persistence
test reuses its ID on relaunch. Ordinary Simulator and TestFlight builds do not enable this
feature and keep their usual data locations. The test mode adds no remote control or model
inspection API.

The runner installs only the supplied test copy and refuses the production/development bundle
IDs. It retains an `.xcresult` bundle, including failure screenshots, and never uploads to
Apple. Use `--derived-data` and `--result-bundle` to keep build products and evidence on a
chosen drive. `--only-testing SolidCraftUITests/SolidCraftUITests/<method>` runs one case;
repeat the option to select several related workflows for a regression run.
Test execution is serial on the selected Simulator, without cloned devices.
An empty or misspelled test selection cannot produce a successful runner exit.

The suite uses English app labels. Its 22 cases exercise these independent workflows;
their presence in the suite does not establish that the current build has passed them:

| XCTest workflow | Observable result |
| --- | --- |
| 01 Launch and rotation | The workspace renders in both orientations; finger taps change the input mode and the mode survives rotation |
| 02 Empty sketch | Home, New design and the XY plane lead to an editable sketch; finishing removes the empty sketch and returns to the model workspace |
| 03 Rectangle and history | A UIKit drag keeps the keyboard hidden and produces four edges at the drag endpoints; Undo removes them and Redo restores them |
| 04 Software Return | Tapping real software keys changes a dimension and Return commits it while keeping the sketch open |
| 05 Dimension Cancel | A second edit is discarded and the previous committed value remains visible |
| 06 Keyboard and rotation | The dimension editor remains above the docked keyboard in portrait and its value can still be committed |
| 07 Long hold | A finger hold opens the sketch context menu; its Undo removes the rectangle and the header's Redo restores it |
| 08 Preferences | The Sketch page remains usable after rotation and finger scrolling changes the visible content |
| 09 Files save and reopen | Cancelling the name sheet preserves the document; Save As completes through the real Files picker, and a process relaunch can reopen the exported design |
| 10 Native accessibility | The UIKit accessibility button for Finish Sketch completes an empty sketch |
| 11 Share | The native share sheet offers Save to Files; cancelling leaves the sample model and input-mode control usable |
| 12 Background and foreground | A draft rectangle and its Undo/Redo history survive Home and foreground activation in the same process |
| 13 Extrusion | A finger-drawn rectangle becomes an Extrude feature; Undo removes the feature and Redo restores it |
| 14 Second window | New Window shows a separate sample document and its own initial Pencil mode while the first scene had an edited finger sketch |
| 15 Files provider cancellation | Cancelling the real destination picker preserves the sketch and Undo/Redo, and another Save As can be opened and cancelled |
| 16 Recovery after relaunch | An unsaved profile is recovered after backgrounding and terminating the app; the recovered sketch can produce an extrusion |
| 17 Touch paste | Text from the Simulator's system clipboard enters the focused dimension field through the native Paste control; software Return commits the value |
| 18 API data sharing | The endpoint and data disclosure are visible; UIKit taps enable and revoke the checkbox, then cancel the unsaved endpoint. A reserved `.invalid` address avoids a real provider. |
| 19 Touch tool shell | Tabs, complete sections, real Extrude activation, automatic/explicit hiding, restoring and the Browser/History corner buttons work after rotation. |
| 20 Document sheet and search | The file sheet survives rotation; the command search accepts native keyboard input and opens the real Extrude editor. |
| 21 Touch layout preferences | Menu moves the tools between screen edges and changes automatic hiding; disabled automatic hiding keeps the list visible while a real tool is active. |
| 22 Floating header | The status bar stays hidden; the document and history cards retain separate 48-point controls, visible workspace text and usable workspace selection in both orientations. |
| 23 Shared touch components | Labels/Icons only changes the real tool list; full sections retain 48-point targets without pin buttons, and the automatic-hiding switch remains operable. |

Assertions inspect visible text, keyboard accessibility and rendered edge pixels. They do
not equate a successful screenshot or a running process with a successful modelling action.
Image coordinates come from the full-screen screenshot, independently of accessibility
window bounds, with EXIF orientation applied before OCR and pixel checks. Native accessibility
assertions additionally exercise the semantic controls exposed through AccessKit.

The earlier nine-case baseline was verified on 2026-12-03 with Xcode 27.2 and iOS 27.0 on a 13-inch iPad Pro (M5)
Simulator: all nine XCTest UI cases passed in one serial run (435 seconds), with the
software keyboard visible in the keyboard cases. This run includes the fix preventing
automatic dimension focus from opening the keyboard during a shape drag. It predates the
Files/Share/multiple-window integration and does not validate the current 22-case suite.

On 2026-12-04 the expanded suite ran on both the 13-inch iPad Pro (M5) and iPad mini (A17 Pro)
Simulators with iOS 27.0 and Xcode 27.2. The retained result bundles show the fixes and reruns:

| Result bundle | Result and follow-up |
| --- | --- |
| `final-pro-17.xcresult` | 15 passed, 2 failed. Both failures were OCR assertions reading the caret or dimension leaders as part of the numeric value. Native field-value assertions and exact number/unit matching with separate leader strokes corrected these checks. |
| `final-mini-17.xcresult` | 13 passed, 4 failed. Two were the same leader-reading issue; two exposed unreachable extrusion confirmation above the keyboard. The transient ribbon fold fixes the latter. |
| `native-value-checks-pro.xcresult` | Cases 06/17 passed with the corrected native field-value assertions. |
| `compact-pro-six.xcresult` | Cases 04/05/06/13/16/17 all passed after the keyboard-layout correction. |
| `compact-mini-six.xcresult` | Cases 04/06/13/16/17 passed. Case 05 exposed the collapsed-menu running-tool toggle mismatch, which is covered by the subsequent routing fix. |
| `final-pro-menu-05.xcresult`, `final-mini-menu-05.xcresult` | The Pro passed case 05 after the routing fix. The mini exposed one more OCR variant: a single separate leader stroke. Matching now permits either separate leader, while retaining the exact value and rejecting an attached negative sign. |
| `final-pro-dimension-05.xcresult`, `final-mini-dimension-05.xcresult` | Case 05 passed on both devices with the final native app bundle and corrected OCR. Ending the tool, reopening the dimension, entering 39 and cancelling visibly restores 25 without leaving the sketch. |

All failures from the full runs have successful targeted reruns. These are full runs followed
by targeted regression runs, not a single uninterrupted 34-case pass.
Each result bundle retains its screenshots and UIKit assertions; the dedicated test app
and normal development app use separate bundles and data locations.

The wireframe prototype was checked on the same two Simulators on **2026-12-07**. The
21-case Pro suite and the mini's targeted workflows have successful runs after the fixes:

| Result bundle | Result and follow-up |
| --- | --- |
| `pro-all-v4.xcresult` | Cases 01–03 passed before case 04 exposed a nested dimension-editor borrow when switching from the number pad to the system keyboard. Occlusion is now resolved before borrowing the editor, with a host regression test. |
| `pro-04-21-v5.xcresult` | 16 passed, 2 failed. Case 11 still expected the old Share label; case 20 exposed the opening touch taking focus back from the new search editor. |
| `pro-final-v6.xcresult` | Cases 11/19/20 passed: native sharing, complete tool sections, rotation, command search, keyboard entry and real Extrude activation/cancellation. Search now waits for the opening gesture to finish before taking keyboard focus. |
| `mini-keyboard-v5.xcresult`, `mini-touch-v4.xcresult` | Cases 06/13 and 19/21 passed. Separate dimension arrowheads confused OCR in 04/17; 20 showed the same search-focus bug. |
| `mini-final-v6.xcresult` | Cases 04/17/19/20 passed with the final native bundle. Dimension assertions retain exact numeric values and units, allowing only separate leader marks around them. |

All 21 Pro scenarios have successful results across these runs; the mini covers cases
04/06/13/17/19/20/21. This is not a single uninterrupted pass on both devices. The final
Simulator build includes the grouped cards and thin grey separators. The complementary host
checks passed all 11 iPad layout cases, 30 desktop search cases, the desktop ribbon/search
geometry case and all 11 live gallery tests (including the touch controls). Eight shared touch
control tests and 31 search-component tests also passed. The iPad layout matrix covers six
sizes/orientations, German labels, safe areas and keyboard insets. Clippy with warnings denied
passed for all targets of the UI kit, UI host and gallery. Formatting, UI-container/module,
asset, locale/list, skill and mesh-decision checks and the six iOS packaging tests passed.

The subsequent floating-header revision was also checked on **2026-12-07**. The first native
run exposed an outdated test region for the now-hidden status bar; the next exposed the tucked
tool handle intercepting the Browser's Origin row. The common panel placement inset fixes the
latter without reserving a full-width band in the viewport. The final `header-pro-v9.xcresult`
passes cases 03/08/19/20/22, and `header-mini-v9.xcresult` passes 03/19/20/22. These include real
finger drawing, Undo/Redo, panel restoration, search with the native keyboard, workspace selection
and both header orientations. All 12 host iPad layout cases, including panel/header separation
at six sizes, passed, together with the desktop geometry check, eight touch-control tests,
11 gallery tests, formatting and the container/module checks. Clippy again passed with warnings
denied for all targets of the UI kit, UI host and gallery. This is a targeted header regression
run, not another full run of all 22 native cases.

The component-board revision was checked on **2026-12-08** in the iPad Pro 13-inch (M5)
Simulator. `selection-dots-20261208/components-native-v1.xcresult` passes cases 03/19/23;
its keyboard cases 04/20 exposed a Simulator configuration problem: hardware-keyboard
emulation left the software keys offscreen. With that emulation disabled,
`components-native-v2.xcresult` passes 04/20/23 on the final bundle, including real software
key input, Return, command search and switching between labelled/icon-only tools. The
shared footer now reserves padding around its larger actions; the touch button contrast
check composites translucent fills over their card before choosing text colours.

All 13 host iPad layout cases, the desktop ribbon/search geometry case, 13 shared touch
component tests, seven command-catalog tests, 20 intent vocabulary tests and 11 gallery
tests passed. Clippy passed with warnings denied for all targets of the UI kit, UI host,
intent crate and gallery. Formatting, diff whitespace, container/module and locale checks
passed. The final Simulator app was also inspected in Light and Dark: a finger tap on the
sample boss's outer rim highlights the edge and adds blue dots beside Fillet and Chamfer,
without shifting the rows. Expanded command sections have no pin-button column. This is
targeted component coverage across two native runs, not a full 23-case rerun or a physical
Apple Pencil test. No distribution upload is part of these checks.

These tests cover UIKit event delivery and the rendered app. Simulator touches are fingers;
they do not prove physical Pencil pressure, tilt, hover, palm rejection feel or device memory
behaviour. OCR also depends on the selected language and visible rendering. Keep the physical
iPad release checks above; do not report the programmatic input suite below as UIKit evidence.

### Complementary programmatic UI suite

Run the focused suite from the repository root with the pinned Rust toolchain and
`cargo-nextest` installed:

```sh
scripts/test-ipad-ui.sh host
```

This exercises the actual shared UI, command handlers and document state in a headless
egui context. Native input tests pass typed finger/Pencil events through the production
`raw_input_hook`, including the first contact's mouse mirror. They assert the outcome of
button presses and gestures, not only that a frame can render. Tests use synthetic documents
and virtual frame time; they do not edit the installed app's designs.

On an Apple Silicon Mac with full Xcode, run the integration and layout tests as native
iOS executables inside a specific, already booted iPad Simulator:

```sh
rustup target add --toolchain 1.99.1 aarch64-apple-ios-sim
xcrun simctl list devices available
scripts/test-ipad-ui.sh simulator <booted-ipad-uuid>
```

The runner refuses an iPhone, unavailable device or unbooted device. It does not choose
`booted` implicitly, install an application, clear its data, create an archive or upload
anything. Native test processes use `simctl spawn`; these are programmatic UI tests, not
XCTest gestures injected into the visible app. The broader host pass additionally runs
private unit/UI modules for dimensions, tool history and navigation.

Both modes explicitly run the vendored keyboard and keyboard-inset tests. Those adapters
are dependency packages and would otherwise be absent from an application-only test run.
They also run the eframe scene-lifecycle regressions against its actual vendored library.
The Simulator mode additionally runs AccessKit's native UIKit integration harness, including
the filtered-container regression. Temporary manifests for these dependency tests live in
the selected target directory; the repository manifests and locks are not rewritten.
Any failure or empty test selection gives a nonzero exit status. The adapter checks still
run when a UI test fails. `CARGO_TARGET_DIR`, `CARGO_BUILD_JOBS` and
`NEXTEST_TEST_THREADS` can set the build location and concurrency; the defaults are two
build jobs and four test processes. Run the host and Simulator modes sequentially if they
share a target directory.

| Area | Automated checks | Main test location |
| --- | --- | --- |
| Complete sketch workflows | Create through the ribbon, draw, switch tools, undo/redo, finish/cancel, continue selecting/navigating | `apps/solidcraft-ios/tests/workspace.rs` |
| Native input ownership | Finger/Pencil arrival order, palm contacts, source changes, cancellation, focus loss and fresh presses in the same frame | `workspace.rs`, `input_sources.rs`, `pencil.rs` |
| Picking and gestures | Forgiving edge taps, multiple selection, joints, dimension labels, long holds, pan/pinch, drawing without moving the camera | `workspace.rs`, `viewport.rs`, `navigation.rs` |
| Dimensions and dialogs | Invalid/empty values, keyboard input, touch/Pencil OK/Cancel, reopening, draft history and document history | `dim_view.rs`, `extrude_edit_tests.rs`, `sketch_shortcut_tests.rs` |
| Layout and reachability | Six mini/11/13-inch logical portrait/landscape viewports, German labels, safe areas, keyboard-reduced space, resizing and reachable controls | `crates/ui-egui/tests/ui_layout.rs`, `workspace.rs` |
| Documents and preferences | Document/view menus, unsaved-close protection, input-mode switching and preservation of desktop choices | `workspace.rs` |
| Larger documents | A 64-body model retains touch picking and Undo/Redo through mini portrait/landscape and narrow-window resizing; this is not a physical-device performance benchmark | `workspace.rs` |
| iOS adapters | Software Return/Tab, ordinary text, docked/floating/hidden keyboard rectangles and invalid inset geometry | `vendor/winit/src/keyboard.rs`, `vendor/egui/crates/egui-winit/src/safe_area.rs` |
| Accessibility | Native UIKit parent/child consistency, public hit testing with offset/scaled views, and clipped bounds for nested controls | `vendor/accesskit-ios/tests/integration/subclassing_adapter.rs`, `vendor/egui/crates/egui/src/context.rs` |

The additional native integrations have these checks and remaining validation limits:

| Integration | Automated evidence and boundary |
| --- | --- |
| Files import/export | Seven native iOS file tests and two UIKit document-bridge unit tests pass: private write guards, legacy Save Copy, traversal/symlink rejection, reservations and cancellation cleanup. The 28 shared save-job cases cover provider acknowledgement and session ownership. UIKit 09/15 use the real picker; iCloud and third-party providers without an installed account/extension remain unverified. |
| Share | `save_job::tests` checks that the snapshot does not save or rename the live document. UIKit 11 opens and cancels the real share sheet; it does not verify every receiving app. |
| Clipboard | `agent_chat::paste::tests` checks one-time consumption of native image events. UIKit 17 exercises system text paste with the native keyboard control. Image copy-paste and device-specific permission behavior still need a device check. |
| Scenes and recovery | `recovery_ui::tests` covers checkpoint ownership and recovery entries. UIKit 12/14 check resume and the second scene's initial state; they do not simulate OS termination or a complete back-and-forth multiwindow session. |
| Pencil actions | Pointer/action tests cover the typed stream and action routing. Physical Pencil pressure, tilt, hover, double-tap, squeeze and palm rejection remain unverified. |
| Accessibility | UIKit 10 uses a real accessible button. Nested Assistant/Preferences dialogs can expose misleading accessibility hit-test/stacking information; test 18 uses visible bounds and real coordinate taps where needed. This is a remaining accessibility limitation, not a full VoiceOver usability audit. |
| API assistants and Keychain | Eight real iOS Simulator tests pass: endpoint consent/revocation, authenticated HTTP, redirects, response limits, timeout/cancellation, trusted TLS with wrong-host/untrusted negative controls, and real Keychain create/read/update/account isolation/delete. The native MCP and shared API-worker tests cover scope and lifecycle. No configured external provider or physical-device Keychain round trip was tested. |
| Downloadable plugins | Disabled in the device beta. Two native iOS policy tests verify rejection of valid packages, previously granted packages, direct/named execution and extension hooks while preserving existing files. Simulator development opt-in retains the Pulley runtime and its limits; it does not certify third-party plugin compatibility or Apple review acceptance. |

Drawing regressions also inspect the IME request on every native finger/Pencil frame and
idle frame within a held rectangle/circle drag. Tablet dimension boxes must not request the
software keyboard just because a first point was placed. Explicitly tapping a field still
opens keyboard editing, and typed sizes, Tab and Return must produce driving dimensions.
Desktop automatic dimension focus keeps its existing behavior.

On 2026-12-03 the focused host UI scope, extended with all `sketch_dims` and
`sketch_construction` checks, passed 367 tests. The three software-keyboard and two
keyboard-inset adapter tests also passed. Targeted Clippy for `solidcraft-ios` and
`solidcraft-ui-egui`, including all targets and the `ui-tests` feature, passed with
`-D warnings`. The two new automatic-focus regressions failed before the fix and passed
after it.

On 2026-12-04 the expanded host run passed 331 tests, including the keyboard adapters.
The final save-job run passed all 28 cases after adding provider/session ownership guards;
the two eframe scene-lifecycle tests also passed. The interpreter passed 112 runtime tests,
egui passed 78 tests, and AccessKit passed all twelve native UIKit adapter tests in the iPad
Simulator. The new accessibility regressions failed before their respective fixes and passed
afterward. The UI kit passed 44 Browser/ribbon checks and six footer-action checks, including
native semantic activation and enabled/selected state. All 14 shared layout cases passed after
adding the mini's 443-point keyboard/accessory inset, including real apply/cancel actions and
preservation of the saved ribbon preference. Packaging checks passed all four cases. These are complementary checks, not a
replacement for the XCTest workflows or physical-device validation.

After moving the embedded MCP server to the iOS host, all 63 API-client tests passed in
separate processes using the freshly compiled current UI test binary. This includes the new
transport-factory regression for lifecycle, conversation routing, denied tools and cancellation.
All 17 native host unit tests also passed as separate iOS processes in the Simulator,
including the four relocated MCP scope, cancellation and lifecycle regressions.
The final 15 layout tests passed as native iOS processes too, including the new full-ribbon
versus collapsed-menu tool-toggle regression with both preference values. The unchanged
`ui_layout.rs` test source was linked against the final app's production libraries, selected
from Cargo's artifact JSON, so this run uses the app's dependency features. The local
`agent-layer-native-layout-build.log` and `agent-layer-native-layout-run.log` retain the
compiler inputs, source hash and per-test results.
Direct iOS Clippy checks for both `solidcraft-ios` and `solidcraft-ui-egui`, including all
targets, passed with `-D warnings`; the unchanged vendored egui dependency still emits its
existing `std::f32::EPSILON` deprecation warning. The final normal Simulator bundle builds,
passes strict ad-hoc signature validation and launches with existing development data intact.

The mini API-dialog check exposed a keyboard feedback loop: keyboard insets clipped the
focused URL field, its missing IME output dismissed the keyboard, and the dialog reflowed
again. The ordinary dimension-keyboard control passed on the same fresh mini. iOS edits
now retain IME through clipping and reveal the caret when clip bounds change. Manual
scrolling is not undone; hidden, disabled, noninteractive, read-only and blurred fields
still release IME. The regression failed before the fix, then all eight native TextEdit
checks and all seven desktop controls passed. Final UIKit outcomes are retained alongside
each local release candidate, separately from these programmatic tests.

The API/Files beta preparation passed all 15 native tests (eight API/Keychain and seven
file tests), plus both native document-bridge tests. The Keychain regression first failed
with missing entitlements, then passed after the Simulator linker/signature fix. The TLS
fixture saw exactly one authenticated request at the trusted endpoint and no HTTP requests
at either invalid-certificate endpoint. It uses a disposable Simulator with a temporary
trusted CA and dummy credentials; the runner removes both afterward. It never trusts a test
CA on the Mac or a user's existing Simulator. Stop/revocation drops late replies but does
not abort an already started or queued synchronous request's socket.

To reproduce with Xcode selected and the Rust iOS Simulator target installed:

```sh
SOLIDCRAFT_IOS_SIMULATOR_BUNDLE_ID=io.solidcraft.ipad.securitytests \
SDKROOT="$(xcrun --sdk iphonesimulator --show-sdk-path)" \
cargo test --locked -p solidcraft-ios --bin solidcraft-ios --target aarch64-apple-ios-sim \
  --profile ci --features ui-tests --no-run
python3 scripts/test-ipad-api.py --test-binary "<reported-test-executable>" \
  --results "<new-results-directory>" --include-files
```

The runner explicitly includes the otherwise ignored TLS fixture test and fails an empty
or incomplete selection. Its log and JSON retain the tested binary SHA-256 and exact case
names. This is native transport, Keychain and command testing, separate from the UIKit touch
workflows. All six current packaging tests pass, including Simulator identity/signature
separation and refusing device packages with development plugins enabled.

The beta preparation on 2026-12-04 additionally passed both native iOS plugin-policy tests
and all 112 interpreter tests as iOS Simulator processes. The FIFO regression uses a native
system-call fixture on iOS because the Simulator does not ship the external `mkfifo` utility;
it still checks that reading a granted FIFO without a writer is refused without blocking.
The optional Simulator-only CAD plugin workflow was not rerun end to end. Downloadable
plugins remain disabled in the actual device beta.

The full `cargo xtask fast --no-tests -p solidcraft-ios` run is not green: its standalone
UI-kit check passed 694 tests but failed
`fields::tests::text_overflow_scrolls_without_moving_the_form_or_losing_keyboard_focus`.
The same failure was reproduced on the base sources on 2026-12-02; both field source files
remain identical to base commit `09703ede1113c1c0d14538c56bed9063e0b28da2`.
The retained baseline log and source hashes distinguish this from the iPad changes;
no test expectation was weakened. After fixing the desktop service initializer,
`cargo clippy --locked --workspace --all-targets --profile ci -- -D warnings` passed.
The other structural checks, including licences, passed as well. This is not a claim that
the full project CI passes.

This is a behavioural coverage matrix, not a measured percentage of all iPad UI code.
The programmatic suite does not cover every CAD command, UIKit event delivery, Metal rendering correctness,
real Pencil pressure/tilt/hover, palm rejection feel, system gestures, external keyboards,
Files providers, memory pressure or background termination. Keep the physical-iPad checks
above as a release gate. Passing these tests does not authorize an Apple upload.

### Earlier manual and native checks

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

In that earlier check, the app was installed without clearing its data. The open Sample Plate was saved and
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
