import { notePath } from "./note-path";
import { type EditorState, type Range } from "@codemirror/state";
import { syntaxTree } from "@codemirror/language";
import { Decoration, type DecorationSet, EditorView, ViewPlugin, type ViewUpdate } from "@codemirror/view";
import { syntaxes, type DecorateCtx, type Syntax } from "../../registry";
import { revealed } from "./reveal";
import { timed } from "../../devperf";
import { refreshPreview } from "./refresh";

export interface Built {
  decorations: DecorationSet;
  /** Hidden-markup ranges (replace decorations without widgets). */
  atoms: DecorationSet;
}

/**
 * Walks the syntax tree over `ranges` and collects the decorations of all
 * registered syntaxes. Pure: never touches the document.
 */
export function buildDecorations(state: EditorState, ranges: readonly { from: number; to: number }[]): Built {
  const byNode = new Map<string, Syntax[]>();
  for (const s of syntaxes.all()) {
    for (const name of s.nodes) {
      const l = byNode.get(name);
      if (l) l.push(s);
      else byNode.set(name, [s]);
    }
  }
  const ctx: DecorateCtx = { state, revealed: (from, to) => revealed(state, from, to) };
  const out: Range<Decoration>[] = [];
  const atoms: Range<Decoration>[] = [];
  const tree = syntaxTree(state);
  // A node spanning several visible ranges (around a folded region) is visited once per range:
  // decorate it only the first time, but keep descending so its children in later ranges are seen.
  const done = new Set<string>();
  if (byNode.size > 0) {
    for (const { from, to } of ranges) {
      tree.iterate({
        from,
        to,
        enter(node) {
          const list = byNode.get(node.name);
          if (!list) return;
          const key = `${node.name}:${node.from}`;
          if (done.has(key)) return;
          done.add(key);
          for (const s of list) {
            for (const r of s.decorate(node, ctx)) {
              out.push(r);
              const v = r.value;
              if (v.point && r.to > r.from && !v.spec.widget && !v.spec.block) atoms.push(r);
            }
          }
        },
      });
    }
  }
  return { decorations: Decoration.set(out, true), atoms: Decoration.set(atoms, true) };
}

class PreviewPlugin {
  decorations: DecorationSet;
  atoms: DecorationSet;
  private stale = false;
  destroyed = false;

  constructor(view: EditorView) {
    const b = buildDecorations(view.state, view.visibleRanges);
    this.decorations = b.decorations;
    this.atoms = b.atoms;
  }

  update(u: ViewUpdate): void {
    timed("plugin.update", () => this.run(u));
  }

  destroy(): void {
    this.destroyed = true;
  }

  private run(u: ViewUpdate): void {
    const changed = u.docChanged || u.viewportChanged || u.selectionSet || this.stale || u.transactions.some((t) => t.effects.some((e) => e.is(refreshPreview))) || u.startState.facet(notePath) !== u.state.facet(notePath);
    if (!changed) return;
    if (u.view.composing) {
      // Keep the DOM under the IME stable: only map, rebuild after compositionend.
      if (u.docChanged) {
        this.decorations = this.decorations.map(u.changes);
        this.atoms = this.atoms.map(u.changes);
      }
      this.stale = true;
      return;
    }
    this.stale = false;
    const b = buildDecorations(u.state, u.view.visibleRanges);
    this.decorations = b.decorations;
    this.atoms = b.atoms;
  }
}

export const previewPlugin = ViewPlugin.fromClass(PreviewPlugin, {
  decorations: (p) => p.decorations,
  eventHandlers: {
    compositionend(this: PreviewPlugin, _e, view) {
      // The empty transaction triggers update() once composition state is cleared.
      setTimeout(() => {
        if (!this.destroyed) view.dispatch({});
      }, 0);
    },
  },
  provide: (plugin) =>
    EditorView.atomicRanges.of((view) => view.plugin(plugin)?.atoms ?? Decoration.none),
});
