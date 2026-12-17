#!/bin/sh
# The docking scenario on the desktop: SolidCraft's app docking FieldCraft's on a headless Weston
# this run starts itself (its socket inside <out>), never on a display someone uses; under a time limit.
#   sh scripts/dock-scenario/run-desktop.sh <out> <solidcraft program> <fieldcraft program>
set -eu
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"; out=$(cd "$1" && pwd)
# Weston's socket path must fit in 107 bytes: keep <out> short.
run="$out/rt"
mkdir -p "$run" && chmod 700 "$run"
printf '[core]\nidle-time=0\n' > "$out/weston.ini"
XDG_RUNTIME_DIR="$run" weston --backend=headless --renderer=gl --socket=w --width=1440 --height=900 --config="$out/weston.ini" > "$out/weston.log" 2>&1 &
weston=$!
trap 'kill $weston' EXIT
for _ in $(seq 1 40); do [ -S "$run/w" ] && break; sleep 0.25; done
rc=0
XDG_RUNTIME_DIR="$run" WAYLAND_DISPLAY=w timeout "${TIME_LIMIT:-1800}" env -u DISPLAY python3 -I "$here/desktop.py" "$2" "$3" "$out" "${SCENARIO:-$here/docking.json}" || rc=$?
cat "$out/timing.txt" 2>/dev/null
exit $rc
