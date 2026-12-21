# Native Android tablet preview

This Android app starts from the native iPad interface shipped in TestFlight
0.54.0 (5). It uses the same Rust `SolveApp`, CAD engine, CommandCatalog, touch
host, tool presenters, navigation, preferences, and Light/Dark themes. It does
not embed a website or maintain another set of modelling panels.

The Android host is `apps/solidcraft-android`. Android's NativeActivity hosts
the Rust app; wgpu renders with OpenGL ES 3. A small Java bridge supplies
Android document intents, sharing, and the software keyboard. No CAD operations
or app panels are implemented in Java. The only unsafe app boundaries are the
exported native entry point and the documented JNI handle conversion.

The host deliberately enables only one graphics backend. Android forbids Vulkan
and EGL surfaces from owning the same native window simultaneously; enabling both
in one wgpu instance caused a reproducible startup failure in the tablet emulator.
See the [Vulkan surface contract](https://docs.vulkan.org/refpages/latest/refpages/source/vkCreateAndroidSurfaceKHR.html).

## First local version

- Application ID: `com.solidcraft.app`.
- Android version name: `0.54.0`; initial Android version code: `1`.
- ARM64 tablets running Android 9 / API 28 or later.
- The manifest declares large and extra-large screens, supports rotation and
  resizable windows, and does not request broad storage access.
- The first APK uses a local development signing key. It is not a Play Store
  release and is not published by the build script.

## Input and files

The shared touch controls retain the iPad behaviour: draw with one finger,
navigate with two fingers, and use the same tool/selection controls. Android
Stylus/Eraser input, including Samsung S Pen devices, is identified by the OS
tool type, never by pressure. The native input path preserves pressure, tilt,
orientation, hover, barrel-button state, and cancellation. Hover cannot press a
control; a cancelled palm contact cannot finish a click. Pose and pressure values
are used as reported by Android; available axes vary by digitizer. Bluetooth S Pen
Air Actions are not implemented.

Android system Back uses the shared Escape/tool-cancel path. The app supplies a
native InputConnection for the software keyboard, including composed text.
The top Android status bar is hidden while the app is active. Navigation controls,
display cutouts and the keyboard constrain the usable canvas area; a system edge
swipe may temporarily reveal the status bar.
The preview temporarily opts out of predictive Back animations because winit's
NativeActivity input uses Back key events. A native predictive-Back callback is
needed before removing that opt-out; Android 16 stops dispatching those keys
otherwise ([Android's migration guidance](https://developer.android.com/about/versions/16/behavior-changes-16#predictive-back)).

Open/import uses Android's Storage Access Framework. The provider file is
copied into private app storage before the engine reads it, so editing does not
overwrite the original. Manual Save always offers a new copy through Android's
create-document picker, including after an earlier export or when opening a
saved design. A private working path is not a writable connection to that
provider file. Save All skips these copy-only documents; save them individually
to choose each destination. Editing and automatic recovery remain available.
Save/export first writes a complete private copy; cancelling or failing the
provider transfer keeps the current edits unsaved and preserves the previous
working and exported files. Exports with companion files are
shared as a ZIP bundle. Share uses temporary read grants through a non-exported
content provider. File copying runs on a worker thread.

Review markups are not available in this preview. Their notes and threads live
in a separate `.markups.json` file beside the design, which the single-document
Android picker cannot import or save. Review reads and writes explicitly refuse
instead of showing a misleading empty review list or creating notes that would
be lost on export. Use the desktop app for reviews. Existing pictures embedded
in a `.sc` design remain intact when editing and saving a copy on Android.

Preferences and document recovery live under Android's private files directory.
The shared autosave worker keeps recent edits and checkpoints when the activity
loses focus or suspends. Uninstalling the app removes its private files; export
designs to a document provider to retain them independently of the app.

## Build and install

Required: the repository's Rust toolchain with the `rust-src` component, Android
SDK platform 36, build-tools, NDK 28 or newer, and JDK 17 or newer.
The script uses the installed Android SDK and Android Studio JDK by default on
macOS. Other installations can pass `--sdk`, `--ndk`, and `--java-home`.

```sh
rustup component add rust-src
python3 packaging/android/build.py check
python3 packaging/android/build.py build --version 0.54.0 --build 1
```

The default `ci` profile compiles a usable local preview without release LTO.
Use `--profile release` for an optimized build. `--target-dir` selects the output
directory; otherwise the repository's ignored `target/` is used. Cargo is run
through the pinned rustup toolchain so a system Rust installation cannot hide
the Android target.

Android needs a custom Rust TLS configuration: its 128 pthread keys are not
enough for the shared CAD engine's thread-local variables. The script derives
the pinned compiler's Android target, enables LLVM emulated TLS, and rebuilds
`std` with `build-std`. NDK compiler-rt is linked statically into the single Rust
library. This shares one pthread key instead of allocating one per TLS variable.
`RUSTC_BOOTSTRAP=1` enables the unstable custom-target/build-std options only in
the build's child environment; the desktop/iPad toolchain configuration is unchanged.
The JSON retains the stock triple's filename because some dependencies use exact
Cargo target tables. Do not add a second Rust shared library without revisiting
the [NDK's cross-library TLS caveat](https://github.com/android/ndk/issues/1551).

The APK is written to
`target/android/0.54.0-1/SolidCraft-0.54.0-1-android-arm64.apk`. The matching
`build-record.json` records its digest, version, source commit and dirty state.
The script verifies the APK signature and 16 KiB ZIP alignment. The linker also
uses 16 KiB ELF page alignment. The development key stays under ignored
`target/android/` and must not be used for a public release.

```sh
adb devices -l
adb -s YOUR_TABLET_SERIAL install -r target/android/0.54.0-1/SolidCraft-0.54.0-1-android-arm64.apk
adb -s YOUR_TABLET_SERIAL shell am start -n com.solidcraft.app/.SolidCraftActivity
```

Select the serial explicitly when more than one device or emulator is present.

## Validation and limitations

Package-policy checks: `python3 packaging/tests/android_test.py`.
Native-host unit tests: `cargo test --profile ci -p solidcraft-android --lib`.
The host tests cover safe-area conversion, file boundaries/cancellation, and
pen/finger separation. The shared UI scenarios exercise the same presenters as
the iPad app.

The initial preview was exercised on an ARM64 Android API 37.1 tablet emulator
with 16 KiB pages (2560 × 1600), including both themes, keyboard search, rotation,
and background recovery. The top status bar stayed hidden in the app; system
file-picker screens retained their normal bars.

During the main integration on 9 December 2026, local build 0.59.0 (2) was
installed on the same emulator. A finger drag drew a rectangle without moving
the camera, and the sketch was extruded by 10 mm. Saving a `.sc` copy through the
system picker, cancelling a subsequent Save As with unsaved edits, reopening the
saved copy, and background/resume all passed. No fatal exception, signal, panic,
or TLS-key exhaustion appeared in that run. This smoke test includes the
always-Save-Copy policy and the new upstream document-specific save completion;
it predates the subsequent shared geometry fixes.

Build 0.59.0 (3), including those geometry fixes, also launched successfully,
recovered the finger-drawn sketch, and completed a 10 mm extrusion with Undo
and Redo. A new copy saved through the system picker reopened with its solid
intact, and background/resume retained the model. Its process log contained no
fatal exception or panic. These checks used the emulator; physical stylus and
multi-touch behaviour remain unverified.

Before sharing broadly, test a representative Samsung tablet: drawing,
two-finger navigation, selecting edges, pen hover and pressure, palm rejection,
dimensions with the software keyboard, rotation/multi-window, background
recovery, and saving/reopening/exporting copies. Simulator input cannot verify
the physical digitizer or palm rejection. This is an experimental first port,
not evidence of full device coverage.

Downloadable plugins, desktop process-based agents, and the desktop updater
are disabled. Direct Android system clipboard access and a native agent credential/transport
integration are not yet supplied. Android TalkBack accessibility needs a
separate native adapter; the iPad's UIKit accessibility bridge is not portable.

Android input contracts:
[advanced stylus features](https://developer.android.com/develop/ui/views/touch-and-input/stylus-input/advanced-stylus-features),
[MotionEvent cancellation](https://developer.android.com/reference/android/view/MotionEvent#FLAG_CANCELED).
