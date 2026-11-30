#!/usr/bin/env bash
# Stop the headless app and compositor started by start.sh.
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$REPO/scripts/gui/env.sh"
for f in app sway; do
  p="$GUI_DIR/$f.pid"; [[ -f "$p" ]] || continue
  pid="$(cat "$p")"
  kill -- -"$pid" 2>/dev/null || kill "$pid" 2>/dev/null
  for _ in $(seq 30); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
  kill -9 -- -"$pid" 2>/dev/null; rm -f "$p"
done
# Only this instance: other harness instances (other GUI_DIR) keep running.
pkill -f "sway -c $GUI_DIR/sway.conf" 2>/dev/null
rm -f "$SOCK" "$RUN_DIR"/wayland-* "$RUN_DIR"/sway-ipc.* 2>/dev/null; true
echo stopped
