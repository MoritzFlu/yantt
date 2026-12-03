import type { EditorView } from "@codemirror/view";
import type { EditorState } from "@codemirror/state";
import { dispatch } from "../ipc";
import { openQuickInput, type Item } from "../shell/quickinput";
import { toastError } from "../shell/toast";
import { errorText } from "../util/error";
import { citeSearch, optionLabel } from "./cite";
import type { CiteItem } from "../gen";

/** Data of the row that reconnects to Zotero. */
const RECONNECT = "cite-reconnect";

/** Whether `pos` is inside an unclosed `[` of its line (`[see @…`), and not inside a wiki-link. */
export function bracketContext(state: EditorState, pos: number): "yes" | "no" | "wiki" {
  const line = state.doc.lineAt(pos);
  const before = line.text.slice(0, pos - line.from);
  const open = before.lastIndexOf("[");
  if (open < 0 || before.lastIndexOf("]") > open) return "no";
  return open > 0 && before[open - 1] === "[" ? "wiki" : "yes";
}

/** Replaces `from..to` with `@key` inside `[ ]`, else with `[@key]`. */
export function insertCitation(view: EditorView, from: number, to: number, key: string): void {
  const text = bracketContext(view.state, from) === "yes" ? `@${key}` : `[@${key}]`;
  view.dispatch({ changes: { from, to, insert: text }, selection: { anchor: from + text.length }, userEvent: "input.complete" });
}

/**
 * "Zotero offline": ends the per-query back-off and starts a full library refresh, so a
 * Zotero started late is used right away.
 */
export function reconnectZotero(): Promise<void> {
  return dispatch({ type: "citeRefreshLibrary" }).then(
    () => undefined,
    (e) => toastError(`Cannot reach Zotero: ${errorText(e)}`),
  );
}

/** The text of the row saying where the results come from while Zotero is not reachable. */
export function offlineLabel(r: { source: string; bbtMissing?: boolean }, any: boolean): string {
  const what = r.bbtMissing ? "Better BibTeX is not installed or enabled" : "Zotero offline";
  const from = r.source === "export" ? "using the export file" : any ? "using the cache" : "nothing cached";
  return `${what} — ${from} (pick to reconnect)`;
}

const SEARCH_LIMIT = 50;

/**
 * "Citations: Insert Citation…": a search box over the bibliography (several words, any
 * order) that inserts the picked key at `from..to` of `view` (default: the selection).
 */
export function openCitePicker(view: EditorView, initial = "", range?: { from: number; to: number }): () => void {
  const { from, to } = range ?? view.state.selection.main;
  return openQuickInput({
    placeholder: "Search Zotero: author, year, title words",
    initial,
    items: () => [],
    isSearch: () => true,
    async search(q) {
      const r = await citeSearch(q.trim(), SEARCH_LIMIT);
      const rows: Item[] = r.items.map((it: CiteItem) => ({ id: it.citekey, label: optionLabel(it), detail: it.citekey, data: it.citekey }));
      if (r.offline) rows.push({ id: RECONNECT, label: offlineLabel(r, r.items.length > 0), data: RECONNECT });
      return rows;
    },
    empty: () => "No matches",
    onPick(item, query) {
      if (item.data === RECONNECT) {
        // Search again once the wait is over, so the box shows whether Zotero answers now.
        void reconnectZotero().then(() => openCitePicker(view, query, { from, to }));
        return;
      }
      if (typeof item.data !== "string") return;
      insertCitation(view, from, to, item.data);
      view.focus();
    },
  });
}
