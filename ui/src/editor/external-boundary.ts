import { Annotation, type Extension } from "@codemirror/state";
import { undoDepth } from "@codemirror/commands";
import { EditorView } from "@codemirror/view";

/**
 * Marks a transaction that replaced the document with external (disk) text the user chose to
 * adopt (Reload, D93). It is its own undo event; undoing past it is not a plain edit.
 */
export const externalBoundary = Annotation.define<boolean>();

/**
 * Watches the undo history for undo/redo across `externalBoundary` events.
 * `onCrossed` runs when an undo pops a boundary (the document is now older than the disk
 * text that was adopted), `onRestored` when a redo brings every popped boundary back.
 * Typing after an undo drops the popped boundaries for good; the crossed state then stays
 * until the owner resolves it.
 */
export function externalBoundaryWatcher(onCrossed: () => void, onRestored: () => void): Extension {
  /** Undo depth right after each boundary event, oldest first. */
  let depths: number[] = [];
  let crossed = false;
  return EditorView.updateListener.of((u) => {
    if (!u.docChanged) return;
    const depth = undoDepth(u.state);
    for (const tr of u.transactions) {
      if (tr.annotation(externalBoundary)) {
        depths.push(depth);
        crossed = false; // a new adopted state: the owner has resolved what came before
      }
    }
    const undone = u.transactions.some((t) => t.isUserEvent("undo"));
    const redone = u.transactions.some((t) => t.isUserEvent("redo"));
    if (undone || redone) {
      const now = depths.some((d) => d > depth);
      if (now && !crossed) {
        crossed = true;
        onCrossed();
      } else if (!now && crossed) {
        crossed = false;
        onRestored();
      }
      return;
    }
    // A new edit or boundary: boundaries above the (possibly truncated) stack no longer exist.
    if (!u.transactions.some((t) => t.annotation(externalBoundary))) depths = depths.filter((d) => d <= undoDepth(u.startState));
  });
}
