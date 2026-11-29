import { EditorState, type Extension } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import {
  type Action,
  type Diagnostic,
  forEachDiagnostic,
  lintGutter,
  nextDiagnostic,
  openLintPanel,
  previousDiagnostic,
  setDiagnostics,
} from "@codemirror/lint";
import type { DiagItem } from "../gen/DiagItem";
import { openContextMenu } from "../shell/contextmenu";

/**
 * Maps an offset into the saved text (UTF-16 units; the document's own line breaks, so a
 * CRLF counts 2) to a document position (a line break counts 1 in CodeMirror).
 */
export function textToDoc(state: EditorState, off: number): number {
  const extra = state.lineBreak.length - 1;
  if (extra === 0) return Math.min(off, state.doc.length);
  const doc = state.doc;
  // Line n starts at doc.line(n).from + (n - 1) * extra in the saved text.
  let lo = 1;
  let hi = doc.lines;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (doc.line(mid).from + (mid - 1) * extra <= off) lo = mid;
    else hi = mid - 1;
  }
  const line = doc.line(lo);
  return Math.min(line.from + (off - (line.from + (lo - 1) * extra)), line.to);
}

/** The editor view of a core diagnostic. Fixes replace the diagnostic's own range. */
export function toDiagnostics(state: EditorState, items: readonly DiagItem[]): Diagnostic[] {
  const out: Diagnostic[] = [];
  for (const it of items) {
    const from = textToDoc(state, it.from);
    const to = textToDoc(state, it.to);
    if (to <= from) continue;
    const actions: Action[] = it.fixes.map((f) => ({
      name: f.label,
      apply(view, a, b) {
        view.dispatch({ changes: { from: a, to: b, insert: f.insert.replace(/\r?\n/g, view.state.lineBreak) }, userEvent: "input.lint" });
      },
    }));
    out.push({ from, to, severity: it.severity, source: `${it.source}: ${it.rule}`, message: it.message, actions });
  }
  return out;
}

/** Shows `items` (replacing earlier ones). The caller has checked that the text is the saved one. */
export function showDiagnostics(view: EditorView, items: readonly DiagItem[]): void {
  view.dispatch(setDiagnostics(view.state, toDiagnostics(view.state, items)));
}

/** Diagnostics currently shown, in document order. */
export function currentDiagnostics(state: EditorState): Diagnostic[] {
  const out: Diagnostic[] = [];
  forEachDiagnostic(state, (d, from, to) => out.push({ ...d, from, to }));
  return out.sort((a, b) => a.from - b.from);
}

/** The diagnostic under the cursor (the first one when several overlap), or null. */
export function diagnosticAtCursor(state: EditorState): Diagnostic | null {
  const pos = state.selection.main.head;
  const hits = currentDiagnostics(state).filter((d) => d.from <= pos && pos <= d.to);
  return hits.find((d) => (d.actions?.length ?? 0) > 0) ?? hits[0] ?? null;
}

/** Ctrl+.: a menu with the quick fixes of the diagnostic at the cursor. */
export function quickFix(view: EditorView): boolean {
  const d = diagnosticAtCursor(view.state);
  if (!d) return false;
  const acts = d.actions ?? [];
  const c = view.coordsAtPos(d.from);
  const r = view.dom.getBoundingClientRect();
  const at = c ? { x: c.left, y: c.bottom } : { x: r.left, y: r.top };
  openContextMenu(
    acts.length
      ? acts.map((a, i) => ({
          id: `lint-fix-${i}`,
          label: a.name,
          run: () => {
            const cur = currentDiagnostics(view.state).find((x) => x.message === d.message && x.from <= d.from && x.to >= d.from) ?? d;
            a.apply(view, cur.from, cur.to);
            view.focus();
          },
        }))
      : [{ id: "lint-nofix", label: "No quick fix available", disabled: true }],
    at,
    { returnFocus: view.contentDOM, label: d.message },
  );
  return true;
}

const theme = EditorView.theme({
  ".cm-lintRange": { backgroundImage: "none", backgroundRepeat: "no-repeat", textDecorationLine: "underline", textDecorationStyle: "wavy", textUnderlineOffset: "3px" },
  ".cm-lintRange-error": { textDecorationColor: "var(--y-diag-error)" },
  ".cm-lintRange-warning": { textDecorationColor: "var(--y-diag-warn)" },
  ".cm-lintRange-info": { textDecorationColor: "var(--y-diag-info)" },
  ".cm-lintRange-hint": { textDecorationColor: "var(--y-ui-fg-muted)", textDecorationStyle: "dotted" },
  ".cm-lintRange-active": { backgroundColor: "color-mix(in srgb, var(--y-diag-warn) 18%, transparent)" },
  ".cm-gutter-lint": { width: "1em" },
  ".cm-tooltip.cm-tooltip-lint": { backgroundColor: "var(--y-ui-bg)", color: "var(--y-ui-fg)", border: "1px solid var(--y-ui-border)", fontFamily: "var(--y-ui-font, system-ui, sans-serif)", fontSize: "13px" },
  ".cm-diagnostic-error": { borderLeftColor: "var(--y-diag-error)" },
  ".cm-diagnostic-warning": { borderLeftColor: "var(--y-diag-warn)" },
  ".cm-diagnostic-info": { borderLeftColor: "var(--y-diag-info)" },
  ".cm-diagnostic-hint": { borderLeftColor: "var(--y-ui-fg-muted)" },
  ".cm-diagnosticSource": { color: "var(--y-ui-fg-muted)" },
  ".cm-diagnosticAction": { backgroundColor: "var(--y-accent)", color: "var(--y-ui-bg)", borderRadius: "3px" },
  ".cm-panel.cm-panel-lint": { backgroundColor: "var(--y-ui-bg)", color: "var(--y-ui-fg)" },
});

/**
 * Lint display: diagnostics come from the core after a save (never from a `linter()` source),
 * with a gutter, F8 / Shift+F8 to step through them and Ctrl+. for the quick fixes.
 */
export function lintSupport(): Extension {
  return [
    lintGutter(),
    theme,
    keymap.of([
      { key: "F8", run: nextDiagnostic, preventDefault: true },
      { key: "Shift-F8", run: previousDiagnostic, preventDefault: true },
      { key: "Mod-.", run: quickFix, preventDefault: true },
    ]),
  ];
}

export { nextDiagnostic, previousDiagnostic, openLintPanel };
