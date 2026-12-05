#!/usr/bin/env bash
# Run XCTest UI automation against an isolated native SolidCraft Simulator app.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
usage() {
    printf 'Usage: %s --simulator <booted-ipad-uuid> --app <isolated-SolidCraft.app>\n' "$0"
    printf 'Optional: --derived-data <path> --result-bundle <new.xcresult> --only-testing <test-id> (repeatable)\n'
}
fail() { printf '%s\n' "$*" >&2; exit 2; }

simulator=""
app=${IPAD_UI_APP:-}
derived=${IPAD_UI_DERIVED_DATA:-${CARGO_TARGET_DIR:-$repo/target}/ipad/uikit-tests/DerivedData}
result=${IPAD_UI_RESULT_BUNDLE:-}
only=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --simulator|--app|--derived-data|--result-bundle|--only-testing)
            [[ $# -ge 2 && -n "$2" ]] || { usage >&2; exit 2; }
            case "$1" in
                --simulator) simulator=$2 ;;
                --app) app=$2 ;;
                --derived-data) derived=$2 ;;
                --result-bundle) result=$2 ;;
                --only-testing) only+=("$2") ;;
            esac
            shift 2
            ;;
        -h|--help) usage; exit 0 ;;
        *) usage >&2; fail "Unknown argument: $1" ;;
    esac
done
[[ $(uname -s) == Darwin ]] || fail 'Xcode UI tests require macOS.'
[[ -n "$simulator" && -n "$app" ]] || { usage >&2; exit 2; }
[[ -d "$app" && -f "$app/Info.plist" ]] || fail 'Pass the dedicated Simulator .app built with the ui-tests feature.'
app=$(cd "$app" && pwd)
bundle=${SOLIDCRAFT_UI_TEST_BUNDLE_ID:-io.solidcraft.ipad.uitest}
case "$bundle" in
    com.solidcraft.app|io.solidcraft.ipad.dev) fail 'Use an isolated UI-test bundle, not the installed user/development app.' ;;
esac

# Validate the exact installed artifact and destination before installing or launching anything.
python3 - "$app" "$bundle" <<'PY'
import pathlib, plistlib, re, subprocess, sys
app = pathlib.Path(sys.argv[1])
bundle = sys.argv[2]
if not re.fullmatch(r"[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+", bundle):
    sys.exit("Invalid UI-test bundle identifier.")
with (app / "Info.plist").open("rb") as stream:
    info = plistlib.load(stream)
if info.get("CFBundleIdentifier") != bundle:
    sys.exit("The app bundle identifier must match SOLIDCRAFT_UI_TEST_BUNDLE_ID (default io.solidcraft.ipad.uitest).")
executable = info.get("CFBundleExecutable", "")
if not executable or pathlib.Path(executable).name != executable or not (app / executable).is_file():
    sys.exit("The app has no valid bundle executable.")
build = subprocess.check_output(["xcrun", "vtool", "-show-build", str(app / executable)], text=True)
if not re.search(r"^\s*platform IOSSIMULATOR\s*$", build, re.MULTILINE):
    sys.exit("The app must be built for iOS Simulator, not a physical device.")
if 2 not in info.get("UIDeviceFamily", []):
    sys.exit("The app must support iPad.")
PY
xcrun simctl list devices --json | python3 -c '
import json, re, sys
udid = sys.argv[1]
if not re.fullmatch(r"[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}", udid):
    sys.exit("Pass an explicit iPad Simulator UUID.")
devices = [d for group in json.load(sys.stdin)["devices"].values() for d in group]
device = next((d for d in devices if d["udid"].lower() == udid.lower()), None)
if not device or device.get("state") != "Booted" or not device.get("isAvailable"):
    sys.exit("The selected Simulator must be available and already booted.")
if "ipad" not in device.get("deviceTypeIdentifier", "").lower():
    sys.exit("The selected Simulator must be an iPad.")
print("Testing native UIKit in " + device["name"])
' "$simulator"

mkdir -p "$derived"
derived=$(cd "$derived" && pwd)
if [[ -z "$result" ]]; then
    result="$(dirname "$derived")/Results/$(date -u +%Y%m%dT%H%M%SZ)-$$.xcresult"
fi
[[ ! -e "$result" ]] || fail "Result bundle already exists: $result"
mkdir -p "$(dirname "$result")"
result="$(cd "$(dirname "$result")" && pwd)/$(basename "$result")"

# This installs only the explicitly supplied test copy. XCTest also installs its own runner.
# No app data is erased; each Swift test supplies a separate --ui-test-run identifier.
xcrun simctl install "$simulator" "$app"
export TEST_RUNNER_SOLIDCRAFT_UI_TEST_BUNDLE_ID="$bundle"
args=(test -project "$here/SolidCraftUITests.xcodeproj" -scheme SolidCraftUITests
    -destination "platform=iOS Simulator,id=$simulator" -derivedDataPath "$derived"
    -resultBundlePath "$result" -jobs 2 -parallel-testing-enabled NO
    -maximum-concurrent-test-simulator-destinations 1)
for selection in "${only[@]+"${only[@]}"}"; do
    args+=("-only-testing:$selection")
done
printf 'UIKit evidence: %s\n' "$result"
nice -n 10 xcodebuild "${args[@]}"

# Xcode can exit successfully for a misspelled --only-testing selection.
# Require passing execution, including every explicit selection when several are requested.
python3 - "$result" "${only[@]+"${only[@]}"}" <<'PYRESULT'
import json, subprocess, sys
from urllib.parse import unquote, urlsplit

result, *selected = sys.argv[1:]
def read(section):
    return json.loads(subprocess.check_output(["xcrun", "xcresulttool", "get", "test-results", section, "--path", result]))

summary = read("summary")
passed = summary.get("passedTests", 0)
if summary.get("result") != "Passed" or passed < 1 or summary.get("failedTests", 0):
    sys.exit("No successful UIKit test execution was recorded; inspect the result bundle.")
if selected:
    executed = set()
    def visit(nodes):
        for node in nodes:
            if node.get("nodeType") == "Test Case" and node.get("result") == "Passed":
                parts = unquote(urlsplit(node.get("nodeIdentifierURL", "")).path).strip("/").split("/")
                # Xcode's URL starts with the project, followed by target/suite/method.
                executed.add("/".join(parts[1:]))
            visit(node.get("children", []))
    visit(read("tests").get("testNodes", []))
    missing = [item for item in selected if not any(case == item or case.startswith(item + "/") for case in executed)]
    if missing:
        sys.exit("Requested UIKit tests did not execute successfully: " + ", ".join(missing))
print("UIKit tests passed: " + str(passed))
PYRESULT
