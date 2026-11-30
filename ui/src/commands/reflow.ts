import { EditorState, Text, type ChangeSpec } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { commands } from "../registry";
import { activeEditor } from "../editor/controllers";
import { toastError } from "../shell/toast";
import { bodyStart } from "../editor/safe-insert";
import { reflow } from "../editor/reflow";

/**
 * Reflow changes (sentence per line) for the lines touched by the main selection,
 * or for the paragraph at the cursor when the selection is empty. Returns null
 * if the document's line separators are ambiguous.
 *
 * The whole document is reflowed (so code fences, lists and quotes keep their
 * context) and only changes inside the range are kept. Offsets are document
 * offsets: the text is the document joined with "\n", and replaced line breaks
 * are inserted as `Text`, so they become the document's own separator
 * (`state.lineBreak`, set by the editor from the file's EOL).
 */
export function reflowChanges(state: EditorState): ChangeSpec[] | null {
  const doc = state.doc;
  const text = doc.toString();
  // With a CR or CRLF document a lone "\n" inside a line would be mistaken for a line break.
  if (state.lineBreak !== "\n" && text.split("\n").length !== doc.lines) return null;
  const sel = state.selection.main;
  let a = doc.lineAt(sel.from);
  let b = doc.lineAt(sel.to);
  if (sel.empty) {
    const blank = (n: number): boolean => /^\s*$/.test(doc.line(n).text);
    if (blank(a.number)) return [];
    let i = a.number;
    let j = a.number;
    while (i > 1 && !blank(i - 1)) i--;
    while (j < doc.lines && !blank(j + 1)) j++;
    a = doc.line(i);
    b = doc.line(j);
  }
  const out: ChangeSpec[] = [];
  const start = bodyStart(state); // the frontmatter is never reflowed
  for (const c of reflow(text, "\n")) {
    if (c.from >= a.from && c.to <= b.to && c.from >= start) out.push({ from: c.from, to: c.to, insert: Text.of(c.insert.split("\n")) });
  }
  return out;
}

/** Applies the reflow as one undoable transaction; returns the number of changes. */
export function reflowSelection(view: EditorView): number {
  const changes = reflowChanges(view.state);
  if (changes === null) {
    toastError("Cannot reflow: the note mixes line endings", "Make them uniform first.");
    return 0;
  }
  if (changes.length === 0) return 0;
  view.dispatch({ changes, userEvent: "input.reflow", scrollIntoView: true });
  return changes.length;
}

export function registerReflowCommand(): void {
  if (commands.has("edit.reflow")) return;
  commands.register("edit.reflow", {
    id: "edit.reflow",
    title: "Edit: Reflow to Sentence per Line",
    when: () => activeEditor() !== null,
    run: () => {
      const v = activeEditor()?.view;
      if (v) reflowSelection(v);
    },
  });
}
