#!/bin/sh
# The docking scenario in the browser: SolidCraft's and FieldCraft's web sites served by a Caddy of
# this run's own, SolidCraft's page in Chrome's headless shell, under a time limit.
#   sh scripts/dock-scenario/run-web.sh <out> <SolidCraft site> <FieldCraft site>
# The sites must be built for these ports: FieldCraft with FIELDCRAFT_DOCK_HOSTS=http://127.0.0.1:8881,
# SolidCraft with SOLIDCRAFT_WEB_FIELDCRAFT_URL=http://127.0.0.1:8891/. CHROME and CADDY name the
# programs (default: the headless shell under ~/.cache/craft-dock-web, caddy on the PATH or in ~/.local/bin).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"; out=$(cd "$1" && pwd)
export DOCK_HOST_PORT=8881 DOCK_GUEST_PORT=8891
DOCK_HOST_SITE=$(cd "$2" && pwd); DOCK_GUEST_SITE=$(cd "$3" && pwd); export DOCK_HOST_SITE DOCK_GUEST_SITE
caddy=${CADDY:-$(command -v caddy || echo "$HOME/.local/bin/caddy")}
chrome=${CHROME:-$HOME/.cache/craft-dock-web/chrome/chrome-headless-shell-linux64/chrome-headless-shell}
"$caddy" run --config "$here/Caddyfile" --adapter caddyfile > "$out/caddy.txt" 2>&1 &
server=$!
trap 'kill $server' EXIT
sleep 2
rc=0
timeout "${TIME_LIMIT:-1800}" python3 -I "$here/web.py" "$chrome" "http://127.0.0.1:$DOCK_HOST_PORT/" "$out" "${SCENARIO:-$here/docking.json}" "http://127.0.0.1:$DOCK_GUEST_PORT" || rc=$?
cat "$out/timing.txt" 2>/dev/null
exit $rc
