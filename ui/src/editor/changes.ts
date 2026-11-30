import "../styles/changes.css";
import { StateEffect, StateField, Transaction, type Extension } from "@codemirror/state";
import { isolateHistory } from "@codemirror/commands";
import {
  EditorView,
  GutterMarker,
  gutter,
  hoverTooltip,
  keymap,
  showTooltip,
  type Tooltip,
} from "@codemirror/view";
import type { ChangeOrigin } from "../gen/ChangeOrigin";
import { commands, runCommand, statusItems } from "../registry";
import { refreshStatusBar } from "../shell/statusbar";
import { relativeTime } from "../util/time";
import { activeEditor, onActiveEditorChange } from "./controllers";
import { listMarks, markAt, onMarksChange, removeMarks, type MarkEntry } from "./marks";

/** Delay before the hover card appears. */
export const HOVER_MS = 400;
const NONE = "an external process";

/** What the card needs from the editor controller. */
export interface ChangeHost {
  /** Shows the diff of everything that changed since the user last looked. */
  showAll(): void;
}

const hosts = new WeakMap<EditorView, ChangeHost>();

export function registerChangeHost(view: EditorView, host: ChangeHost): void {
  hosts.set(view, host);
}

/** "Changed by claude-code via yantt replace · 2 minutes ago" (D38; an unknown writer is never named). */
export function describeOrigin(o: ChangeOrigin, nowMs: number = Date.now()): string {
  const when = o.at > 0 ? ` · ${relativeTime(o.at / 1000, nowMs)}` : "";
  switch (o.kind) {
    case "socket":
      return `Changed by ${o.client ?? NONE} via yantt${o.op ? " " + o.op : ""}${when}`;
    case "git":
      return `Changed from git ${o.op ?? "pull"}${when}`;
    case "reload":
      return `Reloaded from disk${when}`;
    default:
      return `Changed by ${o.client ?? NONE}${when}`;
  }
}

const VERBS: Record<string, string> = { replace: "rewrote", append: "added to", prepend: "added to", "append-section": "added to", edit: "edited" };

/** Banner text of a conflict: names the cause of the disk change (D38; an unknown writer is never named). */
export function conflictText(o: ChangeOrigin | null | undefined): string {
  const tail = "this note while you had unsaved edits";
  if (!o) return `An external process changed ${tail}`;
  switch (o.kind) {
    case "socket": {
      const verb = VERBS[(o.op ?? "").replace(/_/g, "-")] ?? "changed";
      return `${o.client ?? "An external process"} ${verb} ${tail}`;
    }
    case "git":
      return `git ${o.op ?? "pull"} changed ${tail}`;
    case "local":
      return `A change made in the app (rename or triage) touched ${tail}`;
    default:
      return `${o.client ?? "An external process"} changed ${tail}`;
  }
}

/** Key hints shown next to a conflict banner. */
export const CONFLICT_HINT = "Reload takes the disk version (Ctrl+Z then brings your edits back), Keep mine overwrites it. Esc returns to the editor.";

/** Why a revert was refused, or "ok". */
export type RevertResult = "ok" | "edited" | "too-long" | "gone";

/** Restores the previous text of one hunk as a single undoable (and saved) edit. Refused if the range was edited since. */
export function revertMark(view: EditorView, id: number): RevertResult {
  const m = listMarks(view.state).find((x) => x.id === id);
  const info = m?.info;
  if (!m || !info) return "gone";
  if (info.tooLong) return "too-long";
  const doc = view.state.doc;
  if (doc.sliceString(m.from, m.to) !== info.newText) return "edited";
  const lb = view.state.lineBreak;
  let from = m.from;
  let to = m.to;
  let insert = info.prevText;
  if (info.insertion) {
    insert = "";
    if (doc.sliceString(to, to + lb.length) === lb) to += lb.length;
    else if (from >= lb.length && doc.sliceString(from - lb.length, from) === lb) from -= lb.length;
  }
  view.dispatch({
    changes: { from, to, insert },
    annotations: [Transaction.addToHistory.of(true), isolateHistory.of("full")],
    userEvent: "revert.change",
  });
  return "ok";
}

function closeCard(view: EditorView): void {
  view.dispatch({ effects: setCard.of(null) });
  view.focus();
}

/** The lines of a deleted text, one entry each; an empty text is one blank line. */
export function deletedLines(prevText: string): string[] {
  return prevText.split(/\r?\n/);
}

/** The card for a mark: origin line, previous text, actions. */
export function buildCard(view: EditorView, m: MarkEntry, opts: { focus?: boolean; close?: () => void } = {}): HTMLElement {
  const info = m.info;
  const card = document.createElement("div");
  card.className = "y-change-card";
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-label", "Change details");
  const head = document.createElement("div");
  head.className = "y-change-head";
  head.textContent = info ? describeOrigin(info.origin) : `Changed by ${NONE}`;
  card.append(head);
  if (info) {
    const prev = document.createElement("div");
    prev.className = "y-change-prev";
    if (info.tooLong) {
      prev.classList.add("y-change-note");
      prev.textContent = "(too long — use Show changes)";
    } else if (info.insertion) {
      prev.classList.add("y-change-note");
      prev.textContent = "(added; nothing was replaced)";
    } else {
      // One row per deleted line; blank lines are shown as such, not as nothing (ux4#16).
      for (const line of deletedLines(info.prevText)) {
        const del = document.createElement("del");
        del.className = "y-change-line";
        if (line === "") {
          del.classList.add("y-change-blank");
          del.textContent = "(blank line)";
        } else del.textContent = line;
        prev.append(del);
      }
    }
    card.append(prev);
  }
  const status = document.createElement("div");
  status.className = "y-change-status";
  status.setAttribute("role", "status");
  card.append(status);
  const bar = document.createElement("div");
  bar.className = "y-change-actions";
  const act = (label: string, run: () => void, disabled = false): HTMLButtonElement => {
    const b = document.createElement("button");
    b.className = "y-change-btn";
    b.textContent = label;
    b.disabled = disabled;
    b.addEventListener("click", run);
    bar.append(b);
    return b;
  };
  const done = (): void => (opts.close ? opts.close() : closeCard(view));
  const first = act("Keep", () => {
    removeMarks(view, [m.id]);
    done();
  });
  act(
    "Revert hunk",
    () => {
      const r = revertMark(view, m.id);
      if (r === "ok") done();
      else
        status.textContent =
          r === "edited"
            ? "Not reverted: this text was edited since the change."
            : r === "too-long"
              ? "Not reverted: the previous text is too long to keep."
              : "Not reverted: the change is no longer marked.";
    },
    !info || info.tooLong,
  );
  act("Show all changes", () => {
    done();
    hosts.get(view)?.showAll();
  });
  card.append(bar);
  card.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      done();
    }
  });
  if (opts.focus) queueMicrotask(() => first.focus());
  return card;
}

// --- explicit card (command, gutter click) -------------------------------

const setCard = StateEffect.define<{ id: number; pos: number } | null>();

const cardField = StateField.define<{ id: number; pos: number } | null>({
  create: () => null,
  update(v, tr) {
    for (const e of tr.effects) if (e.is(setCard)) v = e.value;
    if (v && !listMarks(tr.state).some((m) => m.id === v!.id)) return null;
    if (v && tr.docChanged) v = { id: v.id, pos: tr.changes.mapPos(v.pos) };
    return v;
  },
  provide: (f) =>
    showTooltip.from(f, (v): Tooltip | null => {
      if (!v) return null;
      return {
        pos: v.pos,
        above: true,
        strictSide: false,
        create: (view) => {
          const m = listMarks(view.state).find((x) => x.id === v.id);
          return { dom: m ? buildCard(view, m, { focus: true }) : document.createElement("div") };
        },
      };
    }),
});

/** Opens the card of the mark covering (or on the line of) the cursor; false if there is none. */
export function explainChangeAt(view: EditorView): boolean {
  const head = view.state.selection.main.head;
  const line = view.state.doc.lineAt(head);
  const m = markAt(view.state, head) ?? listMarks(view.state).find((x) => x.from <= line.to && x.to >= line.from);
  if (!m) return false;
  view.dispatch({ effects: setCard.of({ id: m.id, pos: Math.min(Math.max(head, m.from), m.to) }) });
  return true;
}

/** Moves the cursor to the next (dir 1) or previous (dir -1) mark, wrapping; false if there is none. */
export function gotoChange(view: EditorView, dir: 1 | -1): boolean {
  const marks = listMarks(view.state);
  if (!marks.length) return false;
  const head = view.state.selection.main.head;
  const next =
    dir === 1 ? (marks.find((m) => m.from > head) ?? marks[0]!) : ([...marks].reverse().find((m) => m.from < head) ?? marks[marks.length - 1]!);
  view.dispatch({ selection: { anchor: next.from }, effects: EditorView.scrollIntoView(next.from, { y: "center" }), userEvent: "select" });
  return true;
}

// --- hover and gutter ------------------------------------------------------

const hover = hoverTooltip(
  (view, pos) => {
    const m = markAt(view.state, pos);
    if (!m) return null;
    return { pos: m.from, end: m.to, above: true, create: () => ({ dom: buildCard(view, m) }) };
  },
  { hoverTime: HOVER_MS },
);

class BarMarker extends GutterMarker {
  toDOM(): Node {
    const el = document.createElement("div");
    el.className = "y-change-bar";
    el.title = "Changed from outside: click for details";
    return el;
  }
}
const BAR = new BarMarker();
class SpacerMarker extends GutterMarker {
  toDOM(): Node {
    const el = document.createElement("div");
    el.style.width = "5px";
    return el;
  }
}
const SPACER = new SpacerMarker();

const bars = gutter({
  class: "y-change-gutter",
  lineMarker(view, line) {
    return listMarks(view.state).some((m) => !m.fading && m.from <= line.to && m.to >= line.from) ? BAR : null;
  },
  lineMarkerChange: (u) =>
    u.docChanged || u.startState.field(cardField) !== u.state.field(cardField) || listMarks(u.startState).length !== listMarks(u.state).length ||
    listMarks(u.startState).some((m, i) => m.id !== listMarks(u.state)[i]?.id || m.fading !== listMarks(u.state)[i]?.fading),
  initialSpacer: () => SPACER,
  domEventHandlers: {
    click(view, line) {
      const m = listMarks(view.state).find((x) => x.from <= line.to && x.to >= line.from);
      if (!m) return false;
      view.dispatch({ effects: setCard.of({ id: m.id, pos: m.from }) });
      return true;
    },
  },
});

/** Card, hover, gutter bar and keys of the change-explanation feature (F5). */
export function changeExplain(): Extension {
  return [
    cardField,
    hover,
    bars,
    keymap.of([
      {
        key: "Escape",
        run: (view) => {
          if (!view.state.field(cardField)) return false;
          closeCard(view);
          return true;
        },
      },
    ]),
  ];
}

// --- commands and status item ------------------------------------------------

/** Number of marks that still await the user (fading ones count as seen). */
export function unseenCount(view: EditorView | undefined): number {
  return view ? listMarks(view.state).filter((m) => !m.fading).length : 0;
}

let registered = false;

/** Registers the commands and the status counter (idempotent). */
export function registerChangeFeatures(): void {
  if (registered && commands.has("editor.explainChange")) return;
  registered = true;
  const withView = (f: (v: EditorView) => void): (() => void) => () => {
    const v = activeEditor()?.view;
    if (v) f(v);
  };
  const reg = (id: string, title: string, run: () => void, keybinding?: string): void => {
    if (commands.has(id)) return;
    commands.register(id, { id, title, run, when: () => activeEditor() !== null, ...(keybinding ? { keybinding } : {}) });
  };
  reg("editor.explainChange", "Editor: Explain Change at Cursor", withView((v) => void explainChangeAt(v)));
  reg("editor.nextChange", "Editor: Next Change", withView((v) => void gotoChange(v, 1)), "Alt+]");
  reg("editor.prevChange", "Editor: Previous Change", withView((v) => void gotoChange(v, -1)), "Alt+[");
  if (!statusItems.has("agent-changes")) {
    statusItems.register("agent-changes", {
      id: "agent-changes",
      side: "right",
      priority: 20,
      render(el) {
        const n = unseenCount(activeEditor()?.view);
        el.hidden = n === 0;
        el.textContent = n === 0 ? "" : `${n} agent change${n === 1 ? "" : "s"}`;
        el.title = "Show the changes since you looked (next change: Alt+])";
      },
      // The Changes tab lists every note; without it (no dock) the click jumps to the next change here.
      onClick: () => (commands.has("view.changes") ? void runCommand("view.changes").catch(() => undefined) : withView((v) => void gotoChange(v, 1))()),
    });
    onMarksChange(refreshStatusBar);
    onActiveEditorChange(refreshStatusBar);
  }
}
