#!/usr/bin/env bash
# Screenshot of the headless output: scripts/gui/shot.sh out.png
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$REPO/scripts/gui/env.sh"
XDG_RUNTIME_DIR="$RUN_DIR" WAYLAND_DISPLAY="$(cat "$GUI_DIR/wayland_display")" grim "${1:?out.png}"
echo "$1"
