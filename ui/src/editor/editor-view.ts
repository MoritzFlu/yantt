import { Compartment, EditorState, StateEffect, type Extension } from "@codemirror/state";
import { EditorView, drawSelection, highlightActiveLine, highlightSpecialChars, keymap } from "@codemirror/view";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import type { DocMeta, Eol } from "../gen";
import { markdown, markdownLanguage } from "@codemirror/lang-markdown";
import { languages } from "@codemirror/language-data";
import { syntaxHighlighting } from "@codemirror/language";
import { MarkExtension } from "./preview/parser/mark";
import { MathExtension } from "./preview/parser/math";
import { WikiLinkExtension } from "./preview/parser/wikilink";
import { CitationExtension } from "./preview/parser/citation";
import { InlineFieldExtension } from "./preview/parser/field";
import { FrontmatterExtension } from "./preview/parser/frontmatter";
import { ConflictExtension } from "./preview/parser/conflict";
import { livePreview } from "./preview";
import { previewHighlight } from "./preview/theme";
import { notePath } from "./preview/note-path";
import { externalChange, externalMarks } from "./marks";
import { changeExplain } from "./changes";
import { conflictSupport } from "./conflict";
import { lintSupport } from "./lint";
import { DEV } from "../devperf";
import { findSupport } from "./find";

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
    fontFamily: '"Literata", Georgia, "Times New Roman", serif',
    fontSize: "var(--y-editor-font-size, 17px)",
    lineHeight: "1.6",
    caretColor: "var(--y-editor-cursor)",
  },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--y-editor-cursor)" },
  "&.cm-focused": { outline: "none" },
  ".cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-content ::selection":
    { background: "var(--y-editor-selection)" },
  ".cm-activeLine": { backgroundColor: "var(--y-editor-line-hl)" },
});

/** Dev-only extension selection for cost attribution (see devhandle.ts). */
export interface DevConfig {
  /** "all" (default), "none", or only the ViewPlugin / only the block StateField. */
  preview?: "all" | "none" | "plugin" | "block";
  marks?: boolean;
  /** Plain CM6: no markdown, no highlighting, no preview, no marks. */
  plain?: boolean;
  /** Markdown language only: "nocode" drops nested code-fence languages. Default "full". */
  md?: "full" | "nocode";
  highlight?: boolean;
}

function extensions(sep: string, onChange: () => void, pathSlot: Compartment, path: string, cfg: DevConfig): Extension[] {
  // Every DevConfig read is guarded by DEV so release builds drop the dev-only branches.
  if (DEV && cfg.plain) {
    return [
      DEV && cfg.md ? markdown({ base: markdownLanguage, codeLanguages: DEV && cfg.md === "nocode" ? [] : languages, extensions: [FrontmatterExtension, ConflictExtension, MarkExtension, MathExtension, WikiLinkExtension, CitationExtension, InlineFieldExtension] }) : [],
      DEV && cfg.highlight ? syntaxHighlighting(previewHighlight) : [],
      EditorState.lineSeparator.of(sep),
      EditorView.lineWrapping,
      history(),
      keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
      drawSelection(),
      highlightActiveLine(),
      highlightSpecialChars({ specialChars: SPECIALS }),
      theme,
    ];
  }
  const preview = DEV ? (cfg.preview ?? "all") : "all";
  return [
      EditorState.lineSeparator.of(sep),
      EditorView.lineWrapping,
      history(),
      keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
      findSupport(),
      drawSelection(),
      highlightActiveLine(),
      highlightSpecialChars({ specialChars: SPECIALS }),
      EditorView.updateListener.of((u) => {
        // External (disk) changes are not user edits: they must not schedule a save.
        if (u.docChanged && !u.transactions.some((t) => t.annotation(externalChange))) onChange();
      }),
      markdown({ base: markdownLanguage, codeLanguages: DEV && cfg.md === "nocode" ? [] : languages, extensions: [FrontmatterExtension, ConflictExtension, MarkExtension, MathExtension, WikiLinkExtension, CitationExtension, InlineFieldExtension] }),
      DEV && cfg.highlight === false ? [] : syntaxHighlighting(previewHighlight),
      pathSlot.of(notePath.of(path)),
      preview === "none" ? [] : livePreview(preview === "all" ? undefined : preview),
      DEV && cfg.marks === false ? [] : [externalMarks(), changeExplain(), conflictSupport()],
      lintSupport(),
      theme,
  ];
}

/** Dev only: reconfigures an editor with a reduced extension set (keeps document and selection). */
export function devReconfigure(view: EditorView, cfg: DevConfig): void {
  const pathSlot = new Compartment();
  const path = view.state.facet(notePath);
  notePathSlot.set(view, pathSlot);
  view.dispatch({ effects: StateEffect.reconfigure.of(extensions(view.state.facet(EditorState.lineSeparator) ?? "\n", () => {}, pathSlot, path, cfg)) });
}

export function createEditor(parent: HTMLElement, text: string, meta: DocMeta, onChange: () => void, path = ""): EditorView {
  const pathSlot = new Compartment();
  const state = EditorState.create({
    doc: text,
    extensions: extensions(separatorFor(meta.eol), onChange, pathSlot, path, {}),
  });
  const view = new EditorView({ state, parent });
  notePathSlot.set(view, pathSlot);
  return view;
}
