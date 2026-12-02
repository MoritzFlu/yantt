import { openSearchPanel, search, searchKeymap } from "@codemirror/search";
import { EditorView, keymap } from "@codemirror/view";
import type { Extension } from "@codemirror/state";

/** The find/replace panel in the theme's UI colours (CM's own buttons use a light gradient). */
const findTheme = EditorView.theme({
  ".cm-panels": { backgroundColor: "var(--y-ui-bg-inset)", color: "var(--y-ui-fg)", fontFamily: "inherit" },
  ".cm-panels.cm-panels-top": { borderBottom: "1px solid var(--y-ui-border)" },
  ".cm-search": { fontSize: "13px", padding: "4px 8px 6px" },
  ".cm-search label": { color: "var(--y-ui-fg-muted)", fontSize: "12px" },
  ".cm-textfield": {
    backgroundColor: "var(--y-ui-bg)",
    color: "var(--y-ui-fg)",
    border: "1px solid var(--y-ui-border)",
    borderRadius: "4px",
    padding: "2px 6px",
    fontSize: "13px",
  },
  ".cm-textfield:focus": { outline: "none", borderColor: "var(--y-accent)" },
  ".cm-button": {
    backgroundImage: "none",
    backgroundColor: "var(--y-ui-bg)",
    color: "var(--y-ui-fg)",
    border: "1px solid var(--y-ui-border)",
    borderRadius: "4px",
    fontSize: "12px",
  },
  ".cm-button:hover": { borderColor: "var(--y-accent)" },
  ".cm-button:active": { backgroundImage: "none", backgroundColor: "var(--y-ui-selection)" },
  ".cm-panel.cm-search [name=close]": { color: "var(--y-ui-fg-muted)", fontSize: "16px" },
  ".cm-searchMatch": { backgroundColor: "color-mix(in srgb, var(--y-accent) 25%, transparent)", outline: "none" },
  ".cm-searchMatch.cm-searchMatch-selected": { backgroundColor: "color-mix(in srgb, var(--y-accent) 50%, transparent)" },
});

/**
 * The panel keys of CM's search keymap only: F3 / Mod-g step (Shift backwards), Escape closes.
 * Mod-f is the app's editor.find; Mod-d, Mod-Shift-l and Mod-Alt-g (multi-cursor, go to line)
 * are dropped. Enter / Shift+Enter and Mod-Alt-Enter (replace all) are the panel's own keys.
 */
const PANEL_KEYS = new Set(["F3", "Mod-g", "Escape"]);
export const findKeymap = searchKeymap.filter((b) => b.key && PANEL_KEYS.has(b.key));

/** Find/replace for an editor: panel at the top, Enter / Shift+Enter step, Escape closes. */
export function findSupport(): Extension {
  return [search({ top: true }), keymap.of(findKeymap), findTheme];
}

/** Opens the find panel in `view` (focusing its field); false without an editor or panel support. */
export function openFind(view: EditorView | null | undefined): boolean {
  return view ? openSearchPanel(view) : false;
}

/** The CodeMirror editor that holds the keyboard focus, if any (e.g. the text-file view). */
export function focusedEditorView(): EditorView | null {
  const el = document.activeElement;
  const dom = el instanceof HTMLElement ? el.closest<HTMLElement>(".cm-editor") : null;
  return dom ? EditorView.findFromDOM(dom) : null;
}
