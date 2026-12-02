import type { EditorView } from "@codemirror/view";
import { commands } from "../registry";
import { activeEditor } from "../editor/controllers";
import { focusedEditorView, openFind } from "../editor/find";

/**
 * True if Ctrl+F must not open a find panel: a quick input or other overlay is open, or a
 * non-CodeMirror text field has the focus (the panel would open behind it).
 */
function findBlocked(focused: EditorView | null): boolean {
  if (document.querySelector(".y-modal-backdrop")) return true;
  if (focused) return false;
  const a = document.activeElement;
  if (!(a instanceof HTMLElement) || a === document.body) return false;
  return a.matches("input, textarea, select, [contenteditable]:not([contenteditable=false])");
}

export function registerFindCommands(): void {
  if (!commands.has("editor.find"))
    commands.register("editor.find", {
      id: "editor.find",
      title: "Edit: Find in Note",
      // Not global: in a terminal Ctrl+F stays readline's forward-char.
      keybinding: "Ctrl+F",
      run: () => {
        const focused = focusedEditorView();
        if (findBlocked(focused)) return;
        void openFind(focused ?? activeEditor()?.view ?? null);
      },
    });
}
