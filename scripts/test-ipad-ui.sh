#!/usr/bin/env bash
# Exercise the shared iPad UI locally. Never install, sign, archive or upload an app.
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
cd "$repo"
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export NEXTEST_TEST_THREADS="${NEXTEST_TEST_THREADS:-4}"

usage() {
    printf 'Usage: %s host | simulator <booted-ipad-uuid>\n' "$0"
}

mode=${1:-host}
cargo_args=(--locked --cargo-profile ci --profile ci --no-fail-fast --no-tests fail)
case "$mode" in
    -h|--help) usage; exit 0 ;;
    host)
        [[ $# -le 1 ]] || { usage >&2; exit 2; }
        ;;
    simulator)
        [[ $# == 2 && $(uname -s) == Darwin ]] || { usage >&2; exit 2; }
        # A specific booted iPad is required; leave other devices and installed app data alone.
        xcrun simctl list devices --json | python3 -c '
import json, re, sys
udid = sys.argv[1]
if not re.fullmatch(r"[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}", udid):
    sys.exit("Expected an explicit iPad Simulator UUID.")
devices = [d for group in json.load(sys.stdin)["devices"].values() for d in group]
device = next((d for d in devices if d["udid"].lower() == udid.lower()), None)
if not device or device.get("state") != "Booted" or not device.get("isAvailable"):
    sys.exit("The selected Simulator must be available and already booted.")
if "ipad" not in device.get("deviceTypeIdentifier", "").lower():
    sys.exit("The selected Simulator must be an iPad.")
print("Testing in " + device["name"])
' "$2"
        export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-17.0}"
        export SDKROOT
        SDKROOT=$(xcrun --sdk iphonesimulator --show-sdk-path)
        export CARGO_TARGET_AARCH64_APPLE_IOS_SIM_RUNNER="xcrun simctl spawn $2"
        cargo_args+=(--target aarch64-apple-ios-sim)
        ;;
    *) usage >&2; exit 2 ;;
esac

if ! cargo nextest --version >/dev/null 2>&1; then
    printf 'Install cargo-nextest first: cargo install --locked cargo-nextest\n' >&2
    exit 2
fi

# Native tests execute the production shared UI with typed iOS input frames. The broader
# host pass also includes the private dimension, history and navigation regression modules.
ui_filter='package(solidcraft-ios) | test(tablet_) | test(ipad)'
ui_args=(-p solidcraft-ios -p solidcraft-ui-egui --bins --test workspace --test ui_layout --test scenarios)
if [[ "$mode" == host ]]; then
    ui_args+=(--lib)
    ui_filter+=' | test(input_sources::tests) | test(pencil) | test(trim_drag_ui_tests) | test(dim_view::tests) | test(navigation::tests) | test(view_confirm) | test(extrude_edit_tests::undo_) | test(sketch_shortcut_tests::spline_) | test(save_job::tests) | test(recovery_ui::tests)'
fi

status=0
if ! nice -n 10 cargo nextest run "${cargo_args[@]}" "${ui_args[@]}" -E "$ui_filter"; then
    status=1
fi
# These patched native adapters are dependencies, not workspace members. Run them explicitly;
# otherwise a green app suite would silently omit software Return/Tab and keyboard avoidance.
if ! nice -n 10 cargo nextest run "${cargo_args[@]}" -p winit --lib -E 'test(keyboard::tests::ios_software_keyboard_)'; then
    status=1
fi
if ! nice -n 10 cargo nextest run "${cargo_args[@]}" -p egui-winit --lib -E 'test(safe_area::tests)'; then
    status=1
fi
# AccessKit's UIKit integration harness must run on the Simulator's main thread. Like
# eframe below, its native dev-dependencies need a standalone generated manifest.
if [[ "$mode" == simulator ]]; then
    accesskit_workspace="${CARGO_TARGET_DIR:-$repo/target}/ipad-accesskit-tests"
    python3 - "$repo" "$accesskit_workspace" <<'PYACCESSKIT'
import json, pathlib, shutil, sys
repo, scratch = map(pathlib.Path, sys.argv[1:])
source = repo / "vendor/accesskit-ios"
scratch.mkdir(parents=True, exist_ok=True)
manifest = (source / "Cargo.toml").read_text()
for path in ["src/lib.rs", "tests/integration/main.rs"]:
    manifest = manifest.replace('path = "' + path + '"', "path = " + json.dumps(str(source / path)))
root = (repo / "Cargo.toml").read_text()
ci = root[root.index("[profile.ci]"):root.index("[profile.release]", root.index("[profile.ci]"))]
(scratch / "Cargo.toml").write_text(manifest + "\n[workspace]\n" + ci)
shutil.copyfile(repo / "Cargo.lock", scratch / "Cargo.lock")
PYACCESSKIT
    if ! cargo metadata --manifest-path "$accesskit_workspace/Cargo.toml" --format-version 1 --filter-platform aarch64-apple-ios-sim >/dev/null; then
        status=1
    elif ! nice -n 10 cargo test --locked --manifest-path "$accesskit_workspace/Cargo.toml" --profile ci --target aarch64-apple-ios-sim --test integration; then
        status=1
    fi
fi
# eframe has native dev-dependencies, so Cargo cannot test it as a non-member from the
# application's workspace. A generated manifest points at its REAL lib.rs and dependencies;
# only generated Cargo metadata lives in the target directory (no copied tests or source edits).
scene_workspace="${CARGO_TARGET_DIR:-$repo/target}/ipad-eframe-scene-tests"
python3 - "$repo" "$scene_workspace" <<'PYSCENE'
import json, pathlib, re, shutil, sys
repo, scratch = map(pathlib.Path, sys.argv[1:])
source = repo / "vendor/egui"
(scratch / "eframe").mkdir(parents=True, exist_ok=True)
manifest = (source / "Cargo.toml").read_text()
manifest = re.sub(r"(?ms)^members = \[.*?^\]", 'members = ["eframe"]', manifest, count=1)
manifest = re.sub(r'path = "([^"]+)"', lambda m: "path = " + json.dumps(str((source / m[1]).resolve())), manifest)
root = (repo / "Cargo.toml").read_text()
ci = root[root.index("[profile.ci]"):root.index("[profile.release]", root.index("[profile.ci]"))]
manifest += "\n" + ci + "\n[patch.crates-io]\nwinit = { path = " + json.dumps(str(repo / "vendor/winit")) + " }\n"
manifest += "accesskit_ios = { path = " + json.dumps(str(repo / "vendor/accesskit-ios")) + " }\n"
(scratch / "Cargo.toml").write_text(manifest)
crate = (source / "crates/eframe/Cargo.toml").read_text()
crate = crate.replace("[lib]", "[lib]\npath = " + json.dumps(str(source / "crates/eframe/src/lib.rs")), 1)
(scratch / "eframe/Cargo.toml").write_text(crate)
shutil.copyfile(repo / "Cargo.lock", scratch / "Cargo.lock")
PYSCENE
scene_features='wgpu_no_default_features,accesskit,links,persistence,default_fonts'
case "$(uname -s)" in
    Darwin) scene_features+=',wgpu/metal' ;;
    Linux) scene_features+=',x11,wayland,wgpu/vulkan' ;;
    MINGW*|MSYS*|CYGWIN*) scene_features+=',wgpu/dx12' ;;
esac
scene_args=(--manifest-path "$scene_workspace/Cargo.toml" --cargo-profile ci --no-fail-fast --no-tests fail
    -p eframe --lib --no-default-features --features "$scene_features" -E 'test(ios_scene_tests)')
scene_platform=$(rustc -vV | sed -n 's/^host: //p')
if [[ "$mode" == simulator ]]; then
    scene_platform=aarch64-apple-ios-sim
    scene_args+=(--target "$scene_platform")
fi
# Resolve eframe's existing dev-only dependencies into the generated lock, seeded above from
# the app lock. The repository locks and manifests remain untouched. Then test that exact lock.
if ! cargo metadata --manifest-path "$scene_workspace/Cargo.toml" --format-version 1 --all-features --filter-platform "$scene_platform" >/dev/null; then
    status=1
elif ! CARGO_TARGET_DIR="$scene_workspace/target" nice -n 10 cargo nextest run --locked "${scene_args[@]}"; then
    status=1
fi
exit "$status"
