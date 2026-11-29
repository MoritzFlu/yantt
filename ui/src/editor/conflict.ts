import "../styles/git.css";
import { StateEffect, StateField, Transaction, type EditorState, type Extension, type Range } from "@codemirror/state";
import { isolateHistory } from "@codemirror/commands";
import { Decoration, EditorView, hoverTooltip, keymap, showTooltip, type DecorationSet, type Tooltip } from "@codemirror/view";

/** One `<<<<<<<` … `>>>>>>>` block of a merge conflict (1-based line numbers of the marker lines). */
export interface ConflictBlock {
  startLine: number;
  /** `|||||||` line of a diff3 block (the base section follows). */
  baseLine: number | null;
  sepLine: number;
  endLine: number;
  /** Labels after the markers (`HEAD`, `origin/main`, …). */
  oursLabel: string;
  theirsLabel: string;
  /** Doc offsets: the whole block from its first marker to the end of its last line. */
  from: number;
  to: number;
}

export type Side = "mine" | "theirs";

const isStart = (t: string): boolean => /^<{7}( |$)/.test(t);
const isBase = (t: string): boolean => /^\|{7}( |$)/.test(t);
const isSep = (t: string): boolean => /^={7}( |$)/.test(t);
const isEnd = (t: string): boolean => /^>{7}( |$)/.test(t);

/** Conflict blocks of the text (well-formed ones only; a stray marker is ignored). */
export function findConflicts(state: EditorState): ConflictBlock[] {
  const doc = state.doc;
  const out: ConflictBlock[] = [];
  let start = 0;
  let base: number | null = null;
  let sep = 0;
  for (let n = 1; n <= doc.lines; n++) {
    const t = doc.line(n).text;
    if (isStart(t)) {
      start = n;
      base = null;
      sep = 0;
    } else if (start && !sep && isBase(t) && base === null) base = n;
    else if (start && !sep && isSep(t)) sep = n;
    else if (start && sep && isEnd(t)) {
      out.push({
        startLine: start,
        baseLine: base,
        sepLine: sep,
        endLine: n,
        oursLabel: doc.line(start).text.slice(8),
        theirsLabel: t.slice(8),
        from: doc.line(start).from,
        to: doc.line(n).to,
      });
      start = 0;
      base = null;
      sep = 0;
    }
  }
  return out;
}

/** The block the cursor is in (any of its lines), or null. */
export function blockAt(state: EditorState, pos: number = state.selection.main.head): ConflictBlock | null {
  return findConflicts(state).find((b) => pos >= b.from && pos <= b.to) ?? null;
}

/** The first block that starts after `pos`, wrapping around; null if there is none. */
export function nextBlock(state: EditorState, pos: number = state.selection.main.head): ConflictBlock | null {
  const all = findConflicts(state);
  return all.find((b) => b.from > pos) ?? all[0] ?? null;
}

/** Text of one side of the block (lines between its markers). */
export function sideText(state: EditorState, b: ConflictBlock, side: Side): string {
  const [a, z] = side === "mine" ? [b.startLine + 1, (b.baseLine ?? b.sepLine) - 1] : [b.sepLine + 1, b.endLine - 1];
  const lines: string[] = [];
  for (let n = a; n <= z; n++) lines.push(state.doc.line(n).text);
  return lines.join(state.lineBreak);
}

/** Text of the base section of a diff3 block, or null. */
export function baseText(state: EditorState, b: ConflictBlock): string | null {
  if (b.baseLine === null) return null;
  const lines: string[] = [];
  for (let n = b.baseLine + 1; n < b.sepLine; n++) lines.push(state.doc.line(n).text);
  return lines.join(state.lineBreak);
}

/** Replaces the block by one side as one undoable edit; false if the block is gone. */
export function takeSide(view: EditorView, b: ConflictBlock, side: Side): boolean {
  const s = view.state;
  const cur = findConflicts(s).find((x) => x.from === b.from && x.endLine === b.endLine);
  if (!cur) return false;
  const lb = s.lineBreak;
  const text = sideText(s, cur, side);
  const lines = text === "" ? 0 : text.split(lb).length;
  const doc = s.doc;
  const last = cur.endLine === doc.lines;
  let from = cur.from;
  const to = last ? cur.to : doc.line(cur.endLine + 1).from;
  const insert = lines === 0 ? "" : last ? text : text + lb;
  if (lines === 0 && last && cur.startLine > 1) from = doc.line(cur.startLine - 1).to;
  view.dispatch({
    changes: { from, to, insert },
    selection: { anchor: from },
    annotations: [Transaction.addToHistory.of(true), isolateHistory.of("full")],
    userEvent: "input.resolve",
  });
  return true;
}

/** Moves the cursor to the next block (wrapping); false if there is none. */
export function gotoNextConflict(view: EditorView): boolean {
  const b = nextBlock(view.state);
  if (!b) return false;
  view.dispatch({ selection: { anchor: b.from }, effects: EditorView.scrollIntoView(b.from, { y: "center" }), userEvent: "select" });
  view.focus();
  return true;
}

// --- highlighting -------------------------------------------------------------

/** Turns the highlighting of conflict blocks on or off (only for notes git reports as conflicted). */
export const setConflictMode = StateEffect.define<boolean>();

function decorate(state: EditorState): DecorationSet {
  const r: Range<Decoration>[] = [];
  const deco = (cls: string, n: number): void => void r.push(Decoration.line({ class: cls }).range(state.doc.line(n).from));
  for (const b of findConflicts(state)) {
    for (let n = b.startLine; n <= b.endLine; n++) {
      const kind =
        n === b.startLine || n === b.sepLine || n === b.endLine || n === b.baseLine
          ? "y-conflict-marker"
          : n < (b.baseLine ?? b.sepLine)
            ? "y-conflict-mine"
            : b.baseLine !== null && n < b.sepLine
              ? "y-conflict-base"
              : "y-conflict-theirs";
      deco(kind, n);
    }
  }
  return Decoration.set(r, true);
}

const conflictField = StateField.define<{ on: boolean; deco: DecorationSet }>({
  create: () => ({ on: false, deco: Decoration.none }),
  update(v, tr) {
    let on = v.on;
    for (const e of tr.effects) if (e.is(setConflictMode)) on = e.value;
    if (!on) return on === v.on ? v : { on, deco: Decoration.none };
    if (on === v.on && !tr.docChanged) return v;
    return { on, deco: decorate(tr.state) };
  },
  provide: (f) => EditorView.decorations.from(f, (v) => v.deco),
});

/** Whether conflict highlighting is on for the editor. */
export function conflictMode(state: EditorState): boolean {
  return state.field(conflictField, false)?.on ?? false;
}

// --- explanation card -----------------------------------------------------------

/** What the card says about the sides (also the keyboard route to the hover text, D38). */
export function explainSides(b: ConflictBlock): string[] {
  const lines = [
    `Mine: your local text${b.oursLabel ? ` (${b.oursLabel})` : ""}, above the ======= line.`,
    `Theirs: the remote text${b.theirsLabel ? ` (${b.theirsLabel})` : ""}, below the ======= line.`,
  ];
  if (b.baseLine !== null) lines.push("Base: the text before either side changed it, between ||||||| and =======.");
  return lines;
}

function buildCard(view: EditorView, b: ConflictBlock, close: () => void): HTMLElement {
  const card = document.createElement("div");
  card.className = "y-conflict-card";
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-label", "Merge conflict");
  const head = document.createElement("div");
  head.className = "y-conflict-head";
  head.textContent = "Merge conflict";
  card.append(head);
  for (const t of explainSides(b)) {
    const p = document.createElement("div");
    p.textContent = t;
    card.append(p);
  }
  const bar = document.createElement("div");
  bar.className = "y-conflict-actions";
  const act = (label: string, side: Side): HTMLButtonElement => {
    const x = document.createElement("button");
    x.type = "button";
    x.className = "y-change-btn";
    x.textContent = label;
    x.addEventListener("click", () => {
      takeSide(view, b, side);
      close();
    });
    bar.append(x);
    return x;
  };
  act("Take mine", "mine");
  act("Take theirs", "theirs");
  card.append(bar);
  card.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close();
      view.focus();
    }
  });
  return card;
}

const setCard = StateEffect.define<number | null>();
const cardField = StateField.define<number | null>({
  create: () => null,
  update(v, tr) {
    for (const e of tr.effects) if (e.is(setCard)) v = e.value;
    if (v !== null && tr.docChanged) v = tr.changes.mapPos(v);
    return v;
  },
  provide: (f) =>
    showTooltip.from(f, (pos): Tooltip | null =>
      pos === null
        ? null
        : {
            pos,
            above: true,
            strictSide: false,
            create: (view) => {
              const b = blockAt(view.state, pos);
              const close = (): void => view.dispatch({ effects: setCard.of(null) });
              if (!b) return { dom: document.createElement("div") };
              const dom = buildCard(view, b, close);
              queueMicrotask(() => dom.querySelector<HTMLElement>("button")?.focus());
              return { dom };
            },
          },
    ),
});

/** Opens the explanation card of the block at the cursor (keyboard route to the hover); false if there is none. */
export function explainConflictAt(view: EditorView): boolean {
  if (!conflictMode(view.state)) return false;
  const b = blockAt(view.state);
  if (!b) return false;
  view.dispatch({ effects: setCard.of(b.from) });
  return true;
}

const hover = hoverTooltip(
  (view, pos) => {
    if (!conflictMode(view.state)) return null;
    const b = blockAt(view.state, pos);
    if (!b) return null;
    return { pos: b.from, end: b.to, above: true, create: () => ({ dom: buildCard(view, b, () => {}) }) };
  },
  { hoverTime: 400 },
);

// --- host (banner) hook -----------------------------------------------------------

const hosts = new WeakMap<EditorView, () => void>();

/** Calls `f` when the document of `view` changes (the banner counts the conflicts left). */
export function onConflictDocChange(view: EditorView, f: () => void): void {
  hosts.set(view, f);
}

export function conflictSupport(): Extension {
  return [
    conflictField,
    cardField,
    hover,
    EditorView.updateListener.of((u) => {
      if (u.docChanged) hosts.get(u.view)?.();
    }),
    keymap.of([
      {
        key: "Escape",
        run: (view) => {
          if (view.state.field(cardField) === null) return false;
          view.dispatch({ effects: setCard.of(null) });
          return true;
        },
      },
    ]),
  ];
}
