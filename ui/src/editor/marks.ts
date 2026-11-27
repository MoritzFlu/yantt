import { Annotation, StateEffect, StateField, type Extension } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin, type DecorationSet } from "@codemirror/view";

/** Marks a transaction as an external (disk) change: it is not a user edit and must not trigger a save. */
export const externalChange = Annotation.define<boolean>();

export const FADE_AFTER_MS = 10_000;
export const FADE_MS = 600;

export interface MarkRange {
  from: number;
  to: number;
}

const addMarksEffect = StateEffect.define<{ id: number; from: number; to: number }[]>();
const fadeMarksEffect = StateEffect.define<number[]>();
const removeMarksEffect = StateEffect.define<number[]>();
const clearMarksEffect = StateEffect.define<null>();

let nextId = 1;

function mark(id: number, fading: boolean): Decoration {
  return Decoration.mark({ class: fading ? "y-mark-external y-mark-fading" : "y-mark-external", id, fading });
}

function specOf(d: Decoration): { id: number; fading: boolean } {
  return d.spec as { id: number; fading: boolean };
}

/** Effects (for use in a transaction) that add marks over ranges in the new document. */
export function addMarksEffects(ranges: readonly MarkRange[]): StateEffect<unknown>[] {
  const items = ranges.filter((r) => r.to > r.from).map((r) => ({ id: nextId++, from: r.from, to: r.to }));
  return items.length ? [addMarksEffect.of(items)] : [];
}

const marksField = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(set, tr) {
    if (tr.docChanged) {
      if (!tr.annotation(externalChange)) {
        // Typing inside a mark removes it.
        const touched: [number, number][] = [];
        tr.changes.iterChangedRanges((fromA, toA) => touched.push([fromA, toA]));
        set = set.update({
          filter: (from, to) =>
            !touched.some(([a, b]) => (a < to && b > from) || (a === b && a > from && a < to)),
        });
      }
      set = set.map(tr.changes);
    }
    for (const e of tr.effects) {
      if (e.is(addMarksEffect)) {
        set = set.update({ add: e.value.map((m) => mark(m.id, false).range(m.from, m.to)), sort: true });
      } else if (e.is(fadeMarksEffect)) {
        const ids = new Set(e.value);
        const re: { from: number; to: number; id: number }[] = [];
        set = set.update({
          filter: (from, to, d) => {
            if (ids.has(specOf(d).id)) {
              re.push({ from, to, id: specOf(d).id });
              return false;
            }
            return true;
          },
        });
        set = set.update({ add: re.map((m) => mark(m.id, true).range(m.from, m.to)), sort: true });
      } else if (e.is(removeMarksEffect)) {
        const ids = new Set(e.value);
        set = set.update({ filter: (_f, _t, d) => !ids.has(specOf(d).id) });
      } else if (e.is(clearMarksEffect)) {
        set = Decoration.none;
      }
    }
    return set;
  },
  provide: (f) => EditorView.decorations.from(f),
});

function prefersReducedMotion(): boolean {
  return typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
}

function ids(set: DecorationSet, fading: boolean): number[] {
  const out: number[] = [];
  const it = set.iter();
  while (it.value) {
    if (specOf(it.value).fading === fading) out.push(specOf(it.value).id);
    it.next();
  }
  return out;
}

/** Fades marks 10 s after they were added while the editor is focused and visible. */
const fader = ViewPlugin.fromClass(
  class {
    private readonly timers = new Map<number, ReturnType<typeof setTimeout>>();
    private readonly removers = new Map<number, ReturnType<typeof setTimeout>>();
    private readonly onFocus = (): void => this.arm();
    private readonly onBlur = (): void => this.disarm();
    private readonly onVis = (): void => (this.active() ? this.arm() : this.disarm());

    constructor(private readonly view: EditorView) {
      view.contentDOM.addEventListener("focus", this.onFocus);
      view.contentDOM.addEventListener("blur", this.onBlur);
      document.addEventListener("visibilitychange", this.onVis);
      this.arm();
    }

    private active(): boolean {
      return this.view.root.activeElement === this.view.contentDOM && document.visibilityState !== "hidden";
    }

    update(): void {
      this.arm();
    }

    private arm(): void {
      const set = this.view.state.field(marksField);
      const live = new Set(ids(set, false));
      for (const [id, t] of this.timers) {
        if (!live.has(id)) {
          clearTimeout(t);
          this.timers.delete(id);
        }
      }
      const all = new Set([...live, ...ids(set, true)]);
      for (const [id, t] of this.removers) {
        if (!all.has(id)) {
          clearTimeout(t);
          this.removers.delete(id);
        }
      }
      if (!this.active()) return;
      for (const id of live) {
        if (this.timers.has(id)) continue;
        this.timers.set(
          id,
          setTimeout(() => this.fade(id), FADE_AFTER_MS),
        );
      }
    }

    private disarm(): void {
      for (const t of this.timers.values()) clearTimeout(t);
      this.timers.clear();
    }

    private fade(id: number): void {
      this.timers.delete(id);
      if (!this.view.dom.isConnected) return;
      if (prefersReducedMotion()) {
        this.view.dispatch({ effects: removeMarksEffect.of([id]) });
        return;
      }
      this.view.dispatch({ effects: fadeMarksEffect.of([id]) });
      this.removers.set(
        id,
        setTimeout(() => {
          this.removers.delete(id);
          if (this.view.dom.isConnected) this.view.dispatch({ effects: removeMarksEffect.of([id]) });
        }, FADE_MS),
      );
    }

    destroy(): void {
      this.disarm();
      for (const t of this.removers.values()) clearTimeout(t);
      this.removers.clear();
      this.view.contentDOM.removeEventListener("focus", this.onFocus);
      this.view.contentDOM.removeEventListener("blur", this.onBlur);
      document.removeEventListener("visibilitychange", this.onVis);
    }
  },
);

/** Extension holding the external-change marks. */
export function externalMarks(): Extension {
  return [marksField, fader];
}

/** Adds marks over ranges of the current document (for the seen-snapshot feature on open). */
export function addExternalMarks(view: EditorView, ranges: readonly MarkRange[]): void {
  const effects = addMarksEffects(ranges);
  if (effects.length) view.dispatch({ effects });
}

/** Removes all marks. */
export function clearExternalMarks(view: EditorView): void {
  view.dispatch({ effects: clearMarksEffect.of(null) });
}

/** Number of marks (fading ones included); for tests and status. */
export function externalMarkCount(view: EditorView): number {
  return view.state.field(marksField).size;
}
