# Shared settings for scripts/gui. Override GUI_DIR to relocate logs/state/notes.
: "${GUI_DIR:=${TMPDIR:-/tmp}/yantt-gui-$UID}"
: "${GUI_W:=1280}" "${GUI_H:=800}"
# Unix socket paths are limited to 108 bytes, so sockets live in a short dir.
RUN_DIR="${GUI_RUN_DIR:-/tmp/yantt-gui-run-$UID}"
SOCK="$RUN_DIR/devhook.sock"
export GUI_DIR GUI_W GUI_H RUN_DIR SOCK
