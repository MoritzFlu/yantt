import { Annotation, StateEffect, StateField, type Extension } from "@codemirror/state";
import { Decoration, EditorView, ViewPlugin, type DecorationSet } from "@codemirror/view";
import type { ChangeOrigin } from "../gen/ChangeOrigin";

/** Marks a transaction as an external (disk) change: it is not a user edit and must not trigger a save. */
export const externalChange = Annotation.define<boolean>();

export const FADE_AFTER_MS = 10_000;
export const FADE_MS = 600;

/** Longest previous text kept per hunk (UTF-16 units of a JS string; close enough to 4 KB for notes). */
export const PREV_MAX = 4096;

/** What explains a mark (F5): who changed the text, the text it replaced, and what it became. */
export interface MarkInfo {
  origin: ChangeOrigin;
  /** Text this hunk replaced ("" for an insertion); empty and `tooLong` if it was over {@link PREV_MAX}. */
  prevText: string;
  tooLong: boolean;
  /** The hunk was inserted between lines: nothing was replaced (Revert deletes it with a line break). */
  insertion: boolean;
  /** The text the hunk consists of (Revert is refused when the range no longer holds exactly this). */
  newText: string;
  /** Unix ms of the change. */
  at: number;
}

/** Builds a {@link MarkInfo}, applying the size cap. */
export function markInfo(origin: ChangeOrigin, prev: string | null, newText: string): MarkInfo {
  const tooLong = prev !== null && prev.length > PREV_MAX;
  return { origin, prevText: prev === null || tooLong ? "" : prev, tooLong, insertion: prev === null, newText, at: origin.at };
}

export interface MarkRange {
  from: number;
  to: number;
  info?: MarkInfo;
}

export interface MarkEntry extends MarkRange {
  id: number;
  fading: boolean;
}

const addMarksEffect = StateEffect.define<{ id: number; from: number; to: number; info?: MarkInfo }[]>();
const fadeMarksEffect = StateEffect.define<number[]>();
const removeMarksEffect = StateEffect.define<number[]>();
const clearMarksEffect = StateEffect.define<null>();

let nextId = 1;

function mark(id: number, fading: boolean, info?: MarkInfo): Decoration {
  return Decoration.mark({ class: fading ? "y-mark-external y-mark-fading" : "y-mark-external", id, fading, info });
}

function specOf(d: Decoration): { id: number; fading: boolean; info?: MarkInfo } {
  return d.spec as { id: number; fading: boolean; info?: MarkInfo };
}

/** Effects (for use in a transaction) that add marks over ranges in the new document. */
export function addMarksEffects(ranges: readonly MarkRange[]): StateEffect<unknown>[] {
  const items = ranges.filter((r) => r.to > r.from).map((r) => ({ id: nextId++, from: r.from, to: r.to, info: r.info }));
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
        set = set.update({ add: e.value.map((m) => mark(m.id, false, m.info).range(m.from, m.to)), sort: true });
      } else if (e.is(fadeMarksEffect)) {
        const ids = new Set(e.value);
        const re: { from: number; to: number; id: number; info?: MarkInfo }[] = [];
        set = set.update({
          filter: (from, to, d) => {
            if (ids.has(specOf(d).id)) {
              re.push({ from, to, id: specOf(d).id, info: specOf(d).info });
              return false;
            }
            return true;
          },
        });
        set = set.update({ add: re.map((m) => mark(m.id, true, m.info).range(m.from, m.to)), sort: true });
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

const markListeners = new Set<() => void>();

/** Calls `f` after any editor's set of marks changed (add, fade, remove, edit); returns an unsubscribe. */
export function onMarksChange(f: () => void): () => void {
  markListeners.add(f);
  return () => void markListeners.delete(f);
}

/** Tells {@link onMarksChange} listeners when the marks of a view changed. */
const notifier = ViewPlugin.fromClass(
  class {
    update(u: { startState: EditorView["state"]; state: EditorView["state"] }): void {
      if (u.startState.field(marksField) !== u.state.field(marksField)) {
        queueMicrotask(() => {
          for (const f of [...markListeners]) f();
        });
      }
    }
    destroy(): void {
      queueMicrotask(() => {
        for (const f of [...markListeners]) f();
      });
    }
  },
);

/** Extension holding the external-change marks. */
export function externalMarks(): Extension {
  return [marksField, fader, notifier];
}

/** All marks of the state in document order (fading ones included). */
export function listMarks(state: EditorView["state"]): MarkEntry[] {
  const out: MarkEntry[] = [];
  const it = state.field(marksField, false)?.iter();
  while (it?.value) {
    const sp = specOf(it.value);
    out.push({ id: sp.id, from: it.from, to: it.to, fading: sp.fading, info: sp.info });
    it.next();
  }
  return out;
}

/** The mark covering `pos` (a mark ends before its last character's right edge, so `to` counts). */
export function markAt(state: EditorView["state"], pos: number): MarkEntry | undefined {
  return listMarks(state).find((m) => pos >= m.from && pos <= m.to);
}

/** Marks them as seen: removes the marks with these ids. */
export function removeMarks(view: EditorView, markIds: readonly number[]): void {
  if (markIds.length) view.dispatch({ effects: removeMarksEffect.of([...markIds]) });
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
