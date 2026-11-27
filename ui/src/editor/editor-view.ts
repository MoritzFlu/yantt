import { Compartment, EditorState } from "@codemirror/state";
import { EditorView, drawSelection, highlightActiveLine, highlightSpecialChars, keymap } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import type { DocMeta, Eol } from "../gen";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { languages } from "@codemirror/language-data";
import { syntaxHighlighting } from "@codemirror/language";
import { MarkExtension } from "./preview/syntax";
import { MathExtension } from "./preview/math-syntax";
import { livePreview } from "./preview";
import { previewHighlight } from "./preview/theme";
import { notePath } from "./preview/note-path";
import { externalChange, externalMarks } from "./marks";

const notePathSlot = new WeakMap<EditorView, Compartment>();

/** Updates the note path of an editor (after the note was renamed or moved). */
export function setNotePath(view: EditorView, path: string): void {
  const c = notePathSlot.get(view);
  if (c) view.dispatch({ effects: c.reconfigure(notePath.of(path)) });
}

export function separatorFor(eol: Eol): string {
  switch (eol) {
    case "crlf":
      return "\r\n";
    case "cr":
      return "\r";
    default:
      return "\n";
  }
}

// CM6's default special-char set (@codemirror/view, `Specials`) without \u000d,
// so that stray "\r" in `mixed` documents stay invisible but are preserved.
const SPECIALS = new RegExp("[\\u0000-\\u0008\\u000a-\\u000c\\u000e-\\u001f\\u007f-\\u009f\\u00ad\\u061c\\u200b\\u200e\\u200f\\u2028\\u2029\\u202d\\u202e\\u2066\\u2067\\u2069\\ufeff\\ufff9-\\ufffc]", "gu");

const theme = EditorView.theme({
  "&": { backgroundColor: "var(--y-editor-bg)", color: "var(--y-editor-fg)", height: "100%" },
  ".cm-scroller": { overflow: "auto" },
  ".cm-content": {
    maxWidth: "var(--y-editor-width, 72ch)",
    margin: "0 auto",
    padding: "48px 24px",
    fontFamily: '"iA Writer Quattro", "IBM Plex Sans", system-ui, sans-serif',
    fontSize: "var(--y-editor-font-size, 16px)",
    lineHeight: "1.6",
    caretColor: "var(--y-editor-cursor)",
  },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--y-editor-cursor)" },
  "&.cm-focused": { outline: "none" },
  ".cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-content ::selection":
    { background: "var(--y-editor-selection)" },
  ".cm-activeLine": { backgroundColor: "var(--y-editor-line-hl)" },
});

export function createEditor(parent: HTMLElement, text: string, meta: DocMeta, onChange: () => void, path = ""): EditorView {
  const pathSlot = new Compartment();
  const state = EditorState.create({
    doc: text,
    extensions: [
      EditorState.lineSeparator.of(separatorFor(meta.eol)),
      EditorView.lineWrapping,
      history(),
      keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
      drawSelection(),
      highlightActiveLine(),
      highlightSpecialChars({ specialChars: SPECIALS }),
      EditorView.updateListener.of((u) => {
        // External (disk) changes are not user edits: they must not schedule a save.
        if (u.docChanged && !u.transactions.some((t) => t.annotation(externalChange))) onChange();
      }),
      markdown({ base: markdownLanguage, codeLanguages: languages, extensions: [MarkExtension, MathExtension] }),
      syntaxHighlighting(previewHighlight),
      pathSlot.of(notePath.of(path)),
      livePreview(),
      externalMarks(),
      theme,
    ],
  });
  const view = new EditorView({ state, parent });
  notePathSlot.set(view, pathSlot);
  return view;
}
