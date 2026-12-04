# Native iPad development app

`apps/solidcraft-ios` runs the existing Rust modelling engine and egui interface directly
through UIKit's winit event loop and wgpu's Metal backend. It does not load a web page.
This is a local development target, not an App Store or TestFlight release.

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
14-point screen-space reach through the existing geometry picker. Finger drags navigate rather
than select, and multi-finger gestures remain navigation. In Finger mode, fingers can use drawing
tools even after a Pencil has been used. Finger navigation uses the existing camera handler.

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
packaging/ios/build.sh simulator
xcrun simctl list devices available
xcrun simctl boot <your-shut-down-ipad-uuid>
xcrun simctl bootstatus <your-ipad-uuid> -b
xcrun simctl install <your-ipad-uuid> target/ipad/simulator/SolidCraft.app
xcrun simctl launch <your-ipad-uuid> io.solidcraft.ipad.dev
```

Append `--sample` to `simctl launch` to open the engine’s Sample Plate for a development
rendering check. Normal launches start with an empty design. Simulator clicks represent a
finger: with the fresh host's Pencil mode enabled, tap to select an edge or drag to navigate.
Switch to Finger in the tablet header to draw with simulated finger input; real Pencil
source/pressure testing requires an iPad.

Choose an iPad Simulator explicitly; avoid changing someone else's booted device. The default
build uses the `ci` profile, two jobs and reduced process priority. Set `CARGO_BUILD_JOBS` or
`IPAD_BUILD_PROFILE` when appropriate. The deployment target is iPadOS 17.0.

`packaging/ios/build.sh device` produces an **unsigned** arm64 device bundle. Installing on a
physical iPad requires the owner's Apple developer team, provisioning profile and signing.
The script does not create credentials, distribute the app or publish anything.

## Files and current limits

Open, Save As, import and export use an in-app picker over the sandbox's **Documents** folder.
The folder is exposed as **Files → On My iPad → SolidCraft**, with Finder file sharing enabled
through Apple’s [document sharing keys](https://developer.apple.com/documentation/fileprovider).
Add external files there first. Existing open designs can be saved normally; Save As requires
a new name and rejects paths and existing directory entries, including symbolic links.
The picker lists up to 512 directory entries and does not traverse subfolders.

This first host does **not** implement `UIDocumentPicker`, direct access to other Files providers,
share sheets, system picture/text clipboard integration, device signing, Apple Pencil hover or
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
