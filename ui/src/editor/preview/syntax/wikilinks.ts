import { Decoration, EditorView, ViewPlugin } from "@codemirror/view";
import { syntaxTree } from "@codemirror/language";
import { EditorState, type Extension, type Range } from "@codemirror/state";
import type { SyntaxNode } from "@lezer/common";
import { autocompletion, type Completion, type CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import type { Hover, Syntax } from "../../../registry";
import { dispatch } from "../../../ipc";
import { cachedNotes, linkTargetFor, listNotes, onNotesChange, resolveWikiTarget } from "../../../notes/cache";
import { toast, toastError } from "../../../shell/toast";
import { openNoteAt, jumpTo } from "../../navigate";
import type { PreviewFeature } from "../feature";
import { hide } from "../helpers";
import { parseWikiInner, type WikiParts } from "../parser/wikilink";
import { refreshPreview } from "../refresh";
import { errorText } from "../../../util/error";

const linkMark = Decoration.mark({ class: "y-wikilink" });
const unresolvedMark = Decoration.mark({ class: "y-wikilink y-wikilink-unresolved" });

/** Offset just after the closing `---` line of a leading frontmatter block, or 0. */
export function frontmatterEnd(state: EditorState): number {
  const doc = state.doc;
  if (doc.lines < 2 || doc.line(1).text.trimEnd() !== "---") return 0;
  for (let i = 2; i <= Math.min(doc.lines, 500); i++) {
    const t = doc.line(i).text.trimEnd();
    if (t === "---" || t === "...") return doc.line(i).to;
  }
  return 0;
}

/** The parts of a WikiLink node and the range of its inner text. */
export function wikiParts(node: SyntaxNode, state: EditorState): (WikiParts & { inner: { from: number; to: number } }) | null {
  const marks = node.getChildren("WikiLinkMark");
  if (marks.length < 2) return null;
  const from = marks[0]!.to;
  const to = marks[marks.length - 1]!.from;
  return { ...parseWikiInner(state.sliceDoc(from, to)), inner: { from, to } };
}

/** Whether the target exists; true while the note list is not loaded (no false "missing" marks). */
function exists(target: string): boolean {
  if (target === "") return true;
  const notes = cachedNotes();
  if (!notes) {
    void listNotes().catch(() => undefined);
    return true;
  }
  return resolveWikiTarget(notes, target) !== null;
}

/** `[[target#heading|alias]]` as a link pill: alias or target shown, brackets hidden unless revealed. */
export const wikiSyntax: Syntax = {
  id: "wikilink",
  nodes: ["WikiLink"],
  decorate(n, ctx) {
    if (n.from < frontmatterEnd(ctx.state)) return [];
    const p = wikiParts(n.node, ctx.state);
    if (!p) return [];
    const mark = exists(p.target) ? linkMark : unresolvedMark;
    const out: Range<Decoration>[] = [];
    const alias = n.node.getChild("WikiLinkAlias");
    const target = n.node.getChild("WikiLinkTarget");
    const marks = n.node.getChildren("WikiLinkMark");
    const open = marks[0]!;
    const close = marks[marks.length - 1]!;
    const shown = alias ?? target;
    const revealed = ctx.revealed(n.from, n.to);
    if (revealed) {
      if (close.from > open.to) out.push(mark.range(open.to, close.from));
      return out;
    }
    if (shown && shown.to > shown.from) out.push(mark.range(shown.from, shown.to));
    out.push(hide.range(open.from, open.to));
    if (alias && alias.from > open.to) out.push(hide.range(open.to, alias.from));
    out.push(hide.range(close.from, close.to));
    return out;
  },
};

function wikiNodeAt(view: EditorView, pos: number): SyntaxNode | null {
  for (let n: SyntaxNode | null = syntaxTree(view.state).resolveInner(pos, 1); n; n = n.parent) {
    if (n.name === "WikiLink") return n;
  }
  return null;
}

export const wikiHover: Hover = {
  id: "wikilink-hover",
  nodes: ["WikiLink"],
  render(node, view) {
    const p = wikiParts(node.node, view.state);
    if (!p || p.target === "") return null;
    const el = document.createElement("div");
    el.className = "y-hover-link";
    const line = document.createElement("div");
    const hint = document.createElement("div");
    hint.className = "y-hover-hint";
    const notes = cachedNotes();
    const r = notes ? resolveWikiTarget(notes, p.target) : null;
    if (r) {
      line.textContent = `${r.note.title} — ${r.note.path}`;
      hint.textContent = r.ambiguous ? "Ambiguous: shortest path chosen. Ctrl+click to open" : "Ctrl+click to open";
    } else {
      line.textContent = notes ? `No note named “${p.target}”` : p.target;
      hint.textContent = notes ? "Not found" : "Loading…";
    }
    el.append(line, hint);
    return el;
  },
};

/** Opens the link at `pos`; false if there is none. */
export async function openWikiLinkAt(view: EditorView, pos: number): Promise<boolean> {
  const node = wikiNodeAt(view, pos);
  if (!node) return false;
  const p = wikiParts(node, view.state);
  if (!p) return false;
  if (p.target === "") {
    if (p.heading) jumpTo(view, { heading: p.heading });
    return true;
  }
  const notes = cachedNotes() ?? (await listNotes()).notes;
  const r = resolveWikiTarget(notes, p.target);
  if (!r) {
    toast(`No note named “${p.target}”`);
    return true;
  }
  openNoteAt(r.note.path, p.heading ? { heading: p.heading } : undefined);
  return true;
}

const domEvents: Extension = EditorView.domEventHandlers({
  mousedown(e, view) {
    if (!(e.ctrlKey || e.metaKey) || e.button !== 0) return false;
    const pos = view.posAtCoords({ x: e.clientX, y: e.clientY });
    if (pos == null || !wikiNodeAt(view, pos)) return false;
    e.preventDefault();
    void openWikiLinkAt(view, pos).catch((err) => toastError(`Could not follow the link: ${errorText(err)}`));
    return true;
  },
});

/** Loads the note list and redraws the pills whenever the index changes (unresolved marks follow). */
const refresher = ViewPlugin.fromClass(
  class {
    private dead = false;
    private readonly off: () => void;
    constructor(private readonly view: EditorView) {
      this.off = onNotesChange(() => this.kick());
      this.kick();
    }
    private kick(): void {
      listNotes().then(
        () => {
          if (!this.dead) this.view.dispatch({ effects: refreshPreview.of(null) });
        },
        () => undefined,
      );
    }
    destroy(): void {
      this.dead = true;
      this.off();
    }
  },
);

const NO_COMPLETION = new Set(["InlineCode", "FencedCode", "CodeBlock", "Frontmatter"]);

function inCode(state: EditorState, pos: number): boolean {
  for (let n: SyntaxNode | null = syntaxTree(state).resolveInner(pos, -1); n; n = n.parent) {
    if (NO_COMPLETION.has(n.name)) return true;
  }
  return false;
}

/** Completion of `[[prefix` from the index: inserts the stem (or the shortest unique path when the stem is ambiguous) and `]]`. */
export async function wikiCompletions(context: CompletionContext): Promise<CompletionResult | null> {
  const m = context.matchBefore(/\[\[[^\[\]\n|#]*/);
  if (!m) return null;
  if (inCode(context.state, context.pos)) return null;
  const prefix = m.text.slice(2);
  const r = await dispatch({ type: "complete", data: { kind: "wikiLink", prefix } });
  if (r.type !== "candidates" || r.data.indexing || r.data.items.length === 0) return null;
  const notes = (await listNotes().catch(() => null))?.notes ?? cachedNotes();
  const options: Completion[] = r.data.items.map((c, i) => {
    const target = notes ? linkTargetFor(notes, c.path) : c.stem;
    return {
    label: c.stem,
    detail: c.title !== c.stem ? c.title : "",
    info: c.path,
    boost: -i,
    apply(view, _c, from, to) {
      const closed = view.state.sliceDoc(to, to + 2) === "]]";
      view.dispatch({
        changes: { from, to, insert: closed ? target : `${target}]]` },
        selection: { anchor: from + target.length + 2 },
        userEvent: "input.complete",
      });
    },
    } satisfies Completion;
  });
  return { from: m.from + 2, options, filter: false };
}

/** An additional source (language data), so other completion sources keep working. */
const completion: Extension = [
  autocompletion({ icons: false }),
  EditorState.languageData.of(() => [{ autocomplete: wikiCompletions }]),
];

/** Wiki-links: pill, Ctrl+click, `[[` autocomplete, hover with the target path. */
export const wikiLinkFeature: PreviewFeature = {
  syntaxes: [wikiSyntax],
  hovers: [wikiHover],
  extensions: [domEvents, refresher, completion],
};
