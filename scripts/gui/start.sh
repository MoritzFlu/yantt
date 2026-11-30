#!/usr/bin/env bash
# Start YANTT headless: private headless sway + debug app with the devhook socket.
# Never touches the user's session (own WAYLAND_DISPLAY, own XDG dirs).
# Usage: scripts/gui/start.sh [--no-build] [--fresh] [notes-dir]
#   --no-build  reuse ui/dist and target/debug/yantt-app (built with --features devhook)
#   --fresh     wipe webview data (localStorage layout etc.) before starting
# Env: GUI_DIR (logs, XDG dirs, default notes; default /tmp/yantt-gui-$UID), GUI_W/GUI_H.
#
# Rule H2 (never start the real `claude` from a test): $GUI_DIR/bin (a read-only copy of
# scripts/gui/fake-claude, refreshed on every start) is put first on the app's PATH and
# YANTT_CLAUDE_BIN=$GUI_DIR/bin/claude is exported. start.sh refuses to start if `claude` on that
# PATH resolves outside $GUI_DIR while YANTT_CLAUDE_BIN is not set. To test "claude not
# installed" set YANTT_CLAUDE_BIN=/nonexistent instead (no fake is installed then). Never rename,
# delete or chmod $GUI_DIR/bin/claude.
# Then: scripts/gui/drive.py --help, scripts/gui/shot.sh out.png, scripts/gui/stop.sh
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$REPO/scripts/gui/env.sh"
BUILD=1; FRESH=0
while [[ "${1:-}" == --* ]]; do
  case "$1" in --no-build) BUILD=0 ;; --fresh) FRESH=1 ;; *) echo "unknown option $1"; exit 2 ;; esac; shift
done
"$REPO/scripts/gui/stop.sh" >/dev/null 2>&1 || true
(( FRESH )) && rm -rf "${GUI_DIR:?}"/{config,cache,data}
mkdir -p "$GUI_DIR"/{state,config,cache,data} "$GUI_DIR/notes"
mkdir -p "$RUN_DIR"; chmod 700 "$RUN_DIR"
NOTES="$(realpath "${1:-$GUI_DIR/notes}")"
[[ -e "$NOTES/welcome.md" || -n "$(ls -A "$NOTES")" ]] || printf '# Welcome\n\nHello from the headless test vault.\n' >"$NOTES/welcome.md"
mkdir -p "$GUI_DIR/state/yantt"

# H2: the PATH of the app: the fake `claude` first. The directory is read-only, so a rename or delete
# (which would let the real `claude` through) fails.
APP_PATH="$PATH"
CLAUDE_BIN="${YANTT_CLAUDE_BIN:-$GUI_DIR/bin/claude}"
if [[ "$CLAUDE_BIN" == "$GUI_DIR/bin/claude" ]]; then
  mkdir -p "$GUI_DIR/bin"; chmod u+w "$GUI_DIR/bin"
  install -m 555 "$REPO/scripts/gui/fake-claude" "$GUI_DIR/bin/claude"
  chmod a-w "$GUI_DIR/bin"
  APP_PATH="$GUI_DIR/bin:$PATH"
fi
_resolved="$(PATH="$APP_PATH" command -v claude || true)"
if [[ -z "${YANTT_CLAUDE_BIN:-}" && -n "$_resolved" && "$_resolved" != "$GUI_DIR"/* ]]; then
  echo "refusing to start: \`claude\` resolves to $_resolved, outside $GUI_DIR (rule H2); set YANTT_CLAUDE_BIN" >&2
  exit 1
fi
# Z1: the harness never reaches the user's real Zotero: [zotero] url is an unused loopback port (or
# GUI_ZOTERO_URL, e.g. a mock). Other settings a tester put in config.toml are kept.
ZURL="${GUI_ZOTERO_URL:-http://127.0.0.1:9}"
CFG="$GUI_DIR/config/yantt/config.toml"
mkdir -p "$GUI_DIR/config/yantt"; touch "$CFG"
if grep -q '^\[zotero\]' "$CFG"; then
  if grep -q '^url *=' "$CFG"; then
    [[ -z "${GUI_ZOTERO_URL:-}" ]] || sed -i "s|^url *=.*|url = \"$ZURL\"|" "$CFG"
  else
    sed -i "s|^\[zotero\]|[zotero]\nurl = \"$ZURL\"|" "$CFG"
  fi
else
  printf '\n[zotero]\nurl = "%s"\n' "$ZURL" >>"$CFG"
fi
printf '{"version":1,"vault":"%s","theme":null}\n' "$NOTES" >"$GUI_DIR/state/yantt/state.json"

if (( BUILD )); then
  [[ -d "$REPO/ui/node_modules" ]] || npm --prefix "$REPO/ui" install
  YANTT_DEV=1 npm --prefix "$REPO/ui" run build >"$GUI_DIR/build.log" 2>&1
  (cd "$REPO" && cargo build -p yantt-app --features devhook >>"$GUI_DIR/build.log" 2>&1) \
    || { echo "build failed, see $GUI_DIR/build.log"; exit 1; }
fi

# H1: every instance runs its own copy of the binary, so another start.sh (which rebuilds
# target/debug) can never replace a running one.
install -m 755 "$REPO/target/debug/yantt-app" "$GUI_DIR/yantt-app"

cat >"$GUI_DIR/sway.conf" <<CONF
output HEADLESS-1 resolution ${GUI_W}x${GUI_H} position 0 0
default_border none
seat * hide_cursor 0
CONF
# Isolated env: XDG_RUNTIME_DIR in scratch, so sway's socket and IPC are private.
env -i HOME="$HOME" PATH="$PATH" XDG_RUNTIME_DIR="$RUN_DIR" \
  WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman \
  setsid sway -c "$GUI_DIR/sway.conf" >"$GUI_DIR/sway.log" 2>&1 &
echo $! >"$GUI_DIR/sway.pid"
for _ in $(seq 50); do ls "$RUN_DIR"/wayland-* >/dev/null 2>&1 && break; sleep 0.1; done
WD="$(basename "$(ls "$RUN_DIR"/wayland-? | head -1)")"
echo "$WD" >"$GUI_DIR/wayland_display"

rm -f "$SOCK"
env -i HOME="$HOME" PATH="$APP_PATH" XDG_RUNTIME_DIR="$RUN_DIR" WAYLAND_DISPLAY="$WD" \
  YANTT_CLAUDE_BIN="$CLAUDE_BIN" YANTT_FAKE_CLAUDE_LOG="$GUI_DIR/fake-claude.log" \
  GDK_BACKEND=wayland WEBKIT_DISABLE_DMABUF_RENDERER=1 LIBGL_ALWAYS_SOFTWARE=1 \
  XDG_STATE_HOME="$GUI_DIR/state" XDG_CONFIG_HOME="$GUI_DIR/config" \
  XDG_CACHE_HOME="$GUI_DIR/cache" XDG_DATA_HOME="$GUI_DIR/data" \
  ${GIT_CONFIG_GLOBAL:+GIT_CONFIG_GLOBAL="$GIT_CONFIG_GLOBAL" GIT_CONFIG_NOSYSTEM=1} \
  YANTT_DEVHOOK_SOCK="$SOCK" YANTT_OPENER=none RUST_BACKTRACE=1 \
  setsid "$GUI_DIR/yantt-app" >"$GUI_DIR/app.log" 2>&1 &
echo $! >"$GUI_DIR/app.pid"
for _ in $(seq 300); do
  [[ -S "$SOCK" ]] && [[ "$("$REPO/scripts/gui/drive.py" eval 'return document.readyState' 2>/dev/null)" == '"complete"' ]] && { echo "ready (WAYLAND_DISPLAY=$WD, logs in $GUI_DIR)"; exit 0; }
  kill -0 "$(cat "$GUI_DIR/app.pid")" 2>/dev/null || { echo "app died, see $GUI_DIR/app.log"; tail -20 "$GUI_DIR/app.log"; exit 1; }
  sleep 0.2
done
echo "timeout waiting for app; see $GUI_DIR/app.log"; exit 1
