import { Decoration, EditorView, ViewPlugin, showTooltip, type Tooltip, type ViewUpdate } from "@codemirror/view";
import { syntaxTree } from "@codemirror/language";
import { EditorState, StateEffect, StateField, type Extension, type Range } from "@codemirror/state";
import type { SyntaxNode } from "@lezer/common";
import { autocompletion, type Completion, type CompletionContext, type CompletionResult } from "@codemirror/autocomplete";
import { commands, type Hover, type Syntax } from "../../../registry";
import { dispatch } from "../../../ipc";
import { BBT_MISSING, cachedCite, citeInfo, citeSearch, onCiteChange, optionLabel, shortLabel, type CiteState } from "../../../notes/cite";
import { cachedNotes, listNotes } from "../../../notes/cache";
import { toast, toastError } from "../../../shell/toast";
import { openNoteAt } from "../../navigate";
import { activeEditor } from "../../controllers";
import type { PreviewFeature } from "../feature";
import { hide } from "../helpers";
import { refreshPreview } from "../refresh";
import { frontmatterEnd } from "./wikilinks";
import { errorText } from "../../../util/error";

const citeMark = Decoration.mark({ class: "y-cite" });
const unresolvedMark = Decoration.mark({ class: "y-cite y-cite-unresolved" });

/** Ancestors in which `@key` is not a citation (link text, image alt, autolinks). */
const NOT_IN = new Set(["Link", "Image", "Autolink", "URL", "LinkReference", "InlineCode", "FencedCode", "CodeBlock", "Frontmatter"]);

function skipped(node: SyntaxNode, state: EditorState): boolean {
  if (node.from < frontmatterEnd(state)) return true;
  for (let n = node.parent; n; n = n.parent) if (NOT_IN.has(n.name)) return true;
  return false;
}

/** The key written in a CitationKey node (`@key` without the `@`). */
const keyText = (state: EditorState, n: { from: number; to: number }): string => state.sliceDoc(n.from + 1, n.to);

/** True when Zotero answered and does not know the key (a missing answer is never "unresolved"). */
function unresolved(key: string): boolean {
  const s = cachedCite(key);
  return !!s && s.item === null && !s.offline;
}

/** `[@a; @b, p. 3]` and bare `@key` as pills; the brackets hide unless the caret is on the line (D9). */
export const citeSyntax: Syntax = {
  id: "citation",
  nodes: ["Citation"],
  decorate(n, ctx) {
    if (skipped(n.node, ctx.state)) return [];
    const out: Range<Decoration>[] = [];
    for (const k of n.node.getChildren("CitationKey")) {
      out.push((unresolved(keyText(ctx.state, k)) ? unresolvedMark : citeMark).range(k.from, k.to));
    }
    const marks = n.node.getChildren("CitationMark");
    if (marks.length === 2 && !ctx.revealed(n.from, n.to)) {
      for (const m of marks) out.push(hide.range(m.from, m.to));
    }
    return out;
  },
};

const msg = errorText;

/** File name stem the core gives the literature note of `key` (mirrors the core). */
function noteStem(key: string): string {
  return key.replace(/[^A-Za-z0-9._+-]/g, "_");
}

/** The literature note of `key` among the cached notes. */
function literatureNote(key: string): string | null {
  const stem = noteStem(key);
  const n = cachedNotes()?.find((x) => x.type === "literature" && x.path.replace(/^.*\//, "") === `${stem}.md`);
  return n?.path ?? null;
}

/** The actions of the card (also used by tests through the buttons' labels). */
export async function openPdf(key: string): Promise<void> {
  try {
    await dispatch({ type: "citeOpenPdf", data: { citekey: key } });
    toast("Opening the PDF in Zotero…");
  } catch (e) {
    toastError(`Could not open the PDF: ${msg(e)}`);
  }
}

export async function openLiteratureNote(key: string): Promise<string | null> {
  try {
    const r = await dispatch({ type: "citeLiteratureNote", data: { citekey: key } });
    if (r.type !== "literatureNote") throw new Error(`unexpected reply: ${r.type}`);
    openNoteAt(r.data.path);
    if (r.data.created) toast(`Created ${r.data.path}`);
    return r.data.path;
  } catch (e) {
    toastError(`Could not create the literature note: ${msg(e)}`);
    return null;
  }
}

/** The card of one citation key: title, authors, year and the actions "Open PDF" and "Create/Open literature note". */
export function buildCiteCard(key: string, opts: { close?: () => void } = {}): HTMLElement {
  const card = document.createElement("div");
  card.className = "y-cite-card";
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-label", "Citation details");
  const title = document.createElement("div");
  title.className = "y-cite-title";
  const meta = document.createElement("div");
  meta.className = "y-cite-meta";
  const id = document.createElement("div");
  id.className = "y-cite-key";
  id.textContent = `@${key}`;
  const bar = document.createElement("div");
  bar.className = "y-cite-actions";
  const button = (label: string, run: () => void): HTMLButtonElement => {
    const b = document.createElement("button");
    b.type = "button";
    b.className = "y-cite-btn";
    b.textContent = label;
    b.addEventListener("click", () => {
      run();
      opts.close?.();
    });
    bar.append(b);
    return b;
  };
  const pdf = button("Open PDF", () => void openPdf(key));
  const note = button("Create literature note", () => void openLiteratureNote(key));
  card.append(title, meta, id, bar);

  const fill = (s: CiteState | null): void => {
    const existing = literatureNote(key);
    note.textContent = existing ? "Open literature note" : "Create literature note";
    if (!s) {
      title.textContent = "Loading…";
      meta.textContent = "";
      pdf.disabled = note.disabled = true;
      return;
    }
    const i = s.item;
    if (!i) {
      title.textContent = s.offline ? `Cannot look up “${key}”` : `No entry for “${key}”`;
      meta.textContent = s.offline ? (s.bbtMissing ? BBT_MISSING : "Zotero is not reachable. Start Zotero (or set [zotero] export_path in the settings).") : "Not in your Zotero library";
      pdf.disabled = true;
      pdf.title = s.offline ? (s.bbtMissing ? "Better BibTeX is not available" : "Zotero is not reachable") : "No entry to open";
      note.disabled = !existing;
      return;
    }
    title.textContent = i.title || key;
    meta.textContent = [i.authors.length ? i.authors.join(", ") : i.shortAuthors, i.year].filter(Boolean).join(" · ");
    pdf.disabled = s.offline || i.hasPdf === false;
    pdf.title = s.offline ? "Zotero is not reachable: start it to open the PDF" : i.hasPdf === false ? "This entry has no PDF" : "";
    note.disabled = false;
  };
  fill(cachedCite(key) ?? null);
  void citeInfo(key).then(fill);
  void listNotes().then(() => fill(cachedCite(key) ?? null), () => undefined);
  return card;
}

export const citeHover: Hover = {
  id: "citation-hover",
  nodes: ["CitationKey"],
  render(node, view) {
    if (skipped(node.node, view.state)) return null;
    return buildCiteCard(keyText(view.state, node));
  },
};

// --- "Citation: Show Details" ---------------------------------------------------

const setCard = StateEffect.define<{ key: string; pos: number } | null>();

const cardField = StateField.define<{ key: string; pos: number } | null>({
  create: () => null,
  update(v, tr) {
    for (const e of tr.effects) if (e.is(setCard)) return e.value;
    return v && tr.docChanged ? null : v;
  },
  provide: (f) =>
    showTooltip.from(f, (v): Tooltip | null =>
      v
        ? {
            pos: v.pos,
            above: true,
            strictSide: false,
            create: (view) => {
              const dom = buildCiteCard(v.key, { close: () => view.dispatch({ effects: setCard.of(null) }) });
              queueMicrotask(() => dom.querySelector<HTMLElement>("button:not(:disabled)")?.focus());
              return { dom };
            },
          }
        : null,
    ),
});

/** The key of the citation at the cursor: the key it touches, else the first of the citation around it. */
export function citationKeyAt(state: EditorState, pos: number): { key: string; from: number } | null {
  let cite: SyntaxNode | null = null;
  for (let n: SyntaxNode | null = syntaxTree(state).resolveInner(pos, -1); n; n = n.parent) {
    if (n.name === "Citation") {
      cite = n;
      break;
    }
  }
  if (!cite || skipped(cite, state)) {
    cite = null;
    for (let n: SyntaxNode | null = syntaxTree(state).resolveInner(pos, 1); n; n = n.parent) {
      if (n.name === "Citation") {
        cite = n;
        break;
      }
    }
  }
  if (!cite || skipped(cite, state)) return null;
  const keys = cite.getChildren("CitationKey");
  const k = keys.find((x) => x.from <= pos && pos <= x.to) ?? keys.find((x) => x.from >= pos) ?? keys[0];
  return k ? { key: keyText(state, k), from: k.from } : null;
}

/** Opens the card of the citation at the cursor; false if the cursor is not on one. */
export function showCitationDetails(view: EditorView): boolean {
  const at = citationKeyAt(view.state, view.state.selection.main.head);
  if (!at) return false;
  view.dispatch({ effects: setCard.of({ key: at.key, pos: at.from }) });
  return true;
}

const cardKeys = EditorView.domEventHandlers({
  keydown(e, view) {
    if (e.key !== "Escape" || !view.state.field(cardField)) return false;
    view.dispatch({ effects: setCard.of(null) });
    return true;
  },
});

let registered = false;

/** Registers "Citation: Show Details" (idempotent). */
export function registerCitationCommands(): void {
  if (registered && commands.has("citation.details")) return;
  registered = true;
  if (commands.has("citation.details")) return;
  commands.register("citation.details", {
    id: "citation.details",
    title: "Citation: Show Details",
    keybinding: "Ctrl+K C",
    when: () => activeEditor() !== null,
    run: () => {
      const v = activeEditor()?.view;
      if (v && !showCitationDetails(v)) toast("The cursor is not on a citation");
    },
  });
}

// --- pills follow the bibliography ----------------------------------------------

/** Asks the core for the keys in view and redraws the pills when answers arrive (unresolved keys dim). */
const refresher = ViewPlugin.fromClass(
  class {
    private dead = false;
    private timer: ReturnType<typeof setTimeout> | undefined;
    private redraw: ReturnType<typeof setTimeout> | undefined;
    private readonly off: () => void;
    constructor(private readonly view: EditorView) {
      this.off = onCiteChange(() => {
        if (this.redraw !== undefined) return;
        this.redraw = setTimeout(() => {
          this.redraw = undefined;
          if (!this.dead) this.view.dispatch({ effects: refreshPreview.of(null) });
        }, 0);
      });
      this.schedule(0);
    }
    update(u: ViewUpdate): void {
      if (u.docChanged || u.viewportChanged) this.schedule(250);
    }
    private schedule(ms: number): void {
      clearTimeout(this.timer);
      this.timer = setTimeout(() => this.scan(), ms);
    }
    private scan(): void {
      if (this.dead) return;
      const { state, viewport } = this.view;
      const keys = new Set<string>();
      syntaxTree(state).iterate({
        from: viewport.from,
        to: viewport.to,
        enter: (n) => {
          if (n.name !== "CitationKey" || skipped(n.node, state)) return;
          const k = keyText(state, n);
          if (!cachedCite(k)) keys.add(k);
        },
      });
      for (const k of keys) void citeInfo(k);
    }
    destroy(): void {
      this.dead = true;
      clearTimeout(this.timer);
      clearTimeout(this.redraw);
      this.off();
    }
  },
);

// --- `@` completion ---------------------------------------------------------------

/** Whether `pos` is inside an unclosed `[` of its line (`[see @…`), and not inside a wiki-link. */
function insideBrackets(state: EditorState, pos: number): "yes" | "no" | "wiki" {
  const line = state.doc.lineAt(pos);
  const before = line.text.slice(0, pos - line.from);
  const open = before.lastIndexOf("[");
  if (open < 0 || before.lastIndexOf("]") > open) return "no";
  return open > 0 && before[open - 1] === "[" ? "wiki" : "yes";
}

const NO_COMPLETION = new Set(["InlineCode", "FencedCode", "CodeBlock", "Frontmatter", "Link", "URL", "Image"]);

function inCode(state: EditorState, pos: number): boolean {
  if (pos <= frontmatterEnd(state)) return true;
  for (let n: SyntaxNode | null = syntaxTree(state).resolveInner(pos, -1); n; n = n.parent) {
    if (NO_COMPLETION.has(n.name)) return true;
  }
  return false;
}

const FOOTER = "cite-footer";

/**
 * Completion of `@prefix` from the bibliography (fuzzy over author, year, title and key).
 * Inserts `@key` inside `[ ]` and `[@key]` elsewhere. While Zotero is not reachable a last,
 * inert row says where the results come from.
 */
export async function citeCompletions(context: CompletionContext): Promise<CompletionResult | null> {
  const m = context.matchBefore(/@[A-Za-z0-9_:.#$%&\-+?<>~/]*/);
  if (!m) return null;
  const prev = m.from > 0 ? context.state.sliceDoc(m.from - 1, m.from) : "";
  if (prev !== "" && !/[\s(\[{"';,*_>-]/.test(prev)) return null;
  if (inCode(context.state, m.from)) return null;
  const where = insideBrackets(context.state, m.from);
  if (where === "wiki") return null;
  let res;
  try {
    res = await citeSearch(m.text.slice(1), 30);
  } catch {
    return null;
  }
  if (res.items.length === 0 && !res.offline) return null;
  const options: Completion[] = res.items.map((it, i) => ({
    label: optionLabel(it),
    detail: it.citekey,
    type: "cite",
    boost: -i,
    apply(view, _c, from, to) {
      const text = where === "yes" ? `@${it.citekey}` : `[@${it.citekey}]`;
      view.dispatch({ changes: { from, to, insert: text }, selection: { anchor: from + text.length }, userEvent: "input.complete" });
    },
  }));
  if (res.offline) {
    const what = res.bbtMissing ? "Better BibTeX is not installed or enabled" : "Zotero offline";
    options.push({
      label: res.source === "export" ? `${what} — using the export file` : res.items.length ? `${what} — using the cache` : `${what} — nothing cached`,
      type: FOOTER,
      boost: -1000,
      apply: () => undefined,
    });
  }
  return { from: m.from, options, filter: false };
}

const completion: Extension = [
  autocompletion({ icons: false, optionClass: (c) => (c.type === FOOTER ? "y-cite-footer" : "") }),
  EditorState.languageData.of(() => [{ autocomplete: citeCompletions }]),
];

/** Citations: Pandoc `[@key]` and bare `@key` pills, hover card, `@` completion and "Citation: Show Details". */
export const citationFeature: PreviewFeature = {
  syntaxes: [citeSyntax],
  hovers: [citeHover],
  extensions: [cardField, cardKeys, refresher, completion],
};

export { shortLabel };
