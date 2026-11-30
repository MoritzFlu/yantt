import type { EditorView } from "@codemirror/view";
import { commands } from "../registry";
import { openQuickInput } from "../shell/quickinput";
import { toast } from "../shell/toast";
import { wrapTransaction } from "../editor/safe-insert";
import { activeEditor } from "../editor/controllers";
import { CLOSE_TAG, openTag, TEXT_COLOURS, type TextColour } from "../editor/preview/syntax/colour";

/**
 * Wraps the selection in `open`/`close`; with an empty selection wraps the word at the cursor.
 * With no word there, nothing is inserted (toast). Never edits the frontmatter (D91).
 */
export function wrapSelection(view: EditorView, open: string, close: string): void {
  const spec = wrapTransaction(view.state, open, close);
  if (spec === "empty") {
    toast("Select text to highlight");
    return;
  }
  if (!spec) {
    toast("The selection is in the note's properties; select text in the note body.");
    return;
  }
  view.dispatch(view.state.update(spec, { userEvent: "input", scrollIntoView: true }));
  view.focus();
}

export function wrapColour(view: EditorView, c: TextColour): void {
  wrapSelection(view, openTag(c), CLOSE_TAG);
}

export function registerFormatCommands(): void {
  commands.register("format.textColour", {
    id: "format.textColour",
    title: "Format: Text Colour…",
    run: () => {
      const view = activeEditor()?.view;
      if (!view) return;
      openQuickInput({
        placeholder: "Text colour",
        items: () => TEXT_COLOURS.map((c) => ({ id: c, label: c })),
        onPick: (item) => wrapColour(view, item.id as TextColour),
      });
    },
  });
  commands.register("format.highlight", {
    id: "format.highlight",
    title: "Format: Highlight",
    run: () => {
      const view = activeEditor()?.view;
      if (view) wrapSelection(view, "==", "==");
    },
  });
}
