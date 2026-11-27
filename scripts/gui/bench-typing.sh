#!/usr/bin/env bash
# Real-app typing benchmark (invariant: p95 key-to-paint < 16 ms on a 5k-line mixed note).
# Writes the generated note into $GUI_DIR/notes, starts the app (build with the dev
# handle: YANTT_DEV=1), opens the note and, in-page, dispatches 200 one-char inserts
# (alternating middle / end of the note). Per iteration it measures
#   dispatch: synchronous EditorView.dispatch (state update + DOM update)
#   raf1:     dispatch -> next requestAnimationFrame callback (just before paint)
#   raf2:     dispatch -> second requestAnimationFrame callback (after first paint)
# (idleRaf is the bare frame interval without edits, as a floor) and prints p50/p95/max of each as JSON.
# Usage: scripts/gui/bench-typing.sh [--no-build]   (the Rust side is the debug build)
set -euo pipefail
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
source "$REPO/scripts/gui/env.sh"
NOTE=bench-5k.md
mkdir -p "$GUI_DIR/notes"
node "$REPO/scripts/gui/gen-bench-note.mjs" 5000 >"$GUI_DIR/notes/$NOTE"
export YANTT_DEV=1
"$REPO/scripts/gui/start.sh" "$@" >/dev/null
trap '"$REPO/scripts/gui/stop.sh" >/dev/null 2>&1 || true' EXIT
D="$REPO/scripts/gui/drive.py"
for _ in $(seq 50); do "$D" eval 'return !!document.querySelector(".y-tree-row")' 2>/dev/null | grep -q true && break; sleep 0.2; done
"$D" eval "const row=[...document.querySelectorAll('.y-tree-row')].find(r=>r.textContent.includes('bench-5k')); if(!row) throw new Error('note not in explorer'); row.click(); return true" >/dev/null
"$D" wait ".cm-content" 15 >/dev/null
sleep 2
"$D" eval '
const dev = globalThis.__yanttDev;
if (!dev) throw new Error("no __yanttDev: build with YANTT_DEV=1");
const view = dev.activeView();
if (!view) throw new Error("no active editor");
const raf = () => new Promise((r) => requestAnimationFrame(() => r()));
const pct = (xs) => { const s = [...xs].sort((a, b) => a - b); const at = (q) => s[Math.min(s.length - 1, Math.ceil(q * s.length) - 1)]; return { p50: +at(0.5).toFixed(2), p95: +at(0.95).toFixed(2), max: +s[s.length - 1].toFixed(2) }; };
const mid = view.state.doc.line(2500).from;
view.dispatch({ selection: { anchor: mid }, effects: view.constructor.scrollIntoView(mid, { y: "center" }) });
await raf(); await raf();
const idle = [];
for (let i = 0; i < 60; i++) { const t = performance.now(); await raf(); idle.push(performance.now() - t); }
const d = [], r1 = [], r2 = [];
let pos = [mid, view.state.doc.length];
for (let i = 0; i < 200; i++) {
  const w = i % 2;
  const t0 = performance.now();
  view.dispatch({ changes: { from: pos[w], insert: "x" }, selection: { anchor: pos[w] + 1 }, scrollIntoView: true, userEvent: "input.type" });
  const t1 = performance.now();
  await raf(); const t2 = performance.now();
  await raf(); const t3 = performance.now();
  d.push(t1 - t0); r1.push(t2 - t0); r2.push(t3 - t0);
  pos = [pos[0] + (w ? 0 : 1), view.state.doc.length];
}
return { lines: view.state.doc.lines, idleRaf: pct(idle), dispatch: pct(d), raf1: pct(r1), raf2: pct(r2) };
'
