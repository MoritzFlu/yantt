import { Compartment, EditorState, StateEffect, Facet, type Extension, type Range } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin, type DecorationSet, type ViewUpdate } from "@codemirror/view";
import { commands } from "../registry";
import { activeEditor } from "./controllers";

const focusFlag = Facet.define<boolean, boolean>({ combine: (v) => v.some(Boolean) });
const typewriterFlag = Facet.define<boolean, boolean>({ combine: (v) => v.some(Boolean) });
const focusSlot = new Compartment();
const typewriterSlot = new Compartment();

const dim = Decoration.line({ class: "y-dim" });

/** [from, to] line numbers of the paragraph (run of non-blank lines) holding `pos`. */
export function paragraphLines(state: EditorState, pos: number): [number, number] {
  const doc = state.doc;
  const blank = (n: number): boolean => /^\s*$/.test(doc.line(n).text);
  const at = doc.lineAt(pos).number;
  if (blank(at)) return [at, at];
  let a = at;
  let b = at;
  while (a > 1 && !blank(a - 1)) a--;
  while (b < doc.lines && !blank(b + 1)) b++;
  return [a, b];
}

function dimOutside(view: EditorView): DecorationSet {
  const { state } = view;
  const [a, b] = paragraphLines(state, state.selection.main.head);
  const out: Range<Decoration>[] = [];
  let last = -1;
  for (const r of view.visibleRanges) {
    let pos = r.from;
    while (pos <= r.to) {
      const line = state.doc.lineAt(pos);
      if (line.from > last && (line.number < a || line.number > b)) out.push(dim.range(line.from));
      last = Math.max(last, line.from);
      pos = line.to + 1;
    }
  }
  return Decoration.set(out);
}

const dimPlugin = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet;
    constructor(view: EditorView) {
      this.decorations = dimOutside(view);
    }
    update(u: ViewUpdate): void {
      if (u.docChanged || u.selectionSet || u.viewportChanged) this.decorations = dimOutside(u.view);
    }
  },
  { decorations: (p) => p.decorations },
);

/** Focus mode: dims every line outside the cursor's paragraph; the active-line highlight is off (CSS on `.y-focus`). */
export function focusModeExtension(): Extension {
  return [focusFlag.of(true), dimPlugin, EditorView.editorAttributes.of({ class: "y-focus" })];
}

/** Typewriter scrolling: keeps the cursor line vertically centred after edits and keyboard moves. */
export function typewriterExtension(): Extension {
  return [
    typewriterFlag.of(true),
    EditorState.transactionExtender.of((tr) => {
      if (!tr.docChanged && !(tr.selection && tr.isUserEvent("select") && !tr.isUserEvent("select.pointer"))) return null;
      return { effects: EditorView.scrollIntoView(tr.newSelection.main.head, { y: "center" }) };
    }),
  ];
}

export function focusModeOn(state: EditorState): boolean {
  return state.facet(focusFlag);
}

export function typewriterOn(state: EditorState): boolean {
  return state.facet(typewriterFlag);
}

function toggleSlot(view: EditorView, slot: Compartment, on: boolean, ext: Extension): void {
  const value = on ? ext : [];
  view.dispatch({
    effects: slot.get(view.state) === undefined ? StateEffect.appendConfig.of(slot.of(value)) : slot.reconfigure(value),
  });
}

export function toggleFocusMode(view: EditorView): boolean {
  const on = !focusModeOn(view.state);
  toggleSlot(view, focusSlot, on, focusModeExtension());
  return on;
}

export function toggleTypewriter(view: EditorView): boolean {
  const on = !typewriterOn(view.state);
  toggleSlot(view, typewriterSlot, on, typewriterExtension());
  if (on) view.dispatch({ effects: EditorView.scrollIntoView(view.state.selection.main.head, { y: "center" }) });
  return on;
}

export function registerFocusCommands(): void {
  if (!commands.has("view.focusMode")) {
    commands.register("view.focusMode", {
      id: "view.focusMode",
      title: "View: Toggle Focus Mode",
      keybinding: "Ctrl+K Z",
      when: () => activeEditor() !== null,
      run: () => {
        const v = activeEditor()?.view;
        if (v) toggleFocusMode(v);
      },
    });
  }
  if (!commands.has("view.typewriter")) {
    commands.register("view.typewriter", {
      id: "view.typewriter",
      title: "View: Toggle Typewriter Scrolling",
      when: () => activeEditor() !== null,
      run: () => {
        const v = activeEditor()?.view;
        if (v) toggleTypewriter(v);
      },
    });
  }
}
