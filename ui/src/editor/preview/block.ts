import { type EditorState, type Range, StateField, type Transaction } from "@codemirror/state";
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { Decoration, type DecorationSet, EditorView, type WidgetType } from "@codemirror/view";
import type { SyntaxNodeRef } from "@lezer/common";
import { revealed } from "./reveal";
import { notePath } from "./note-path";
import { timed } from "../../devperf";

/** Builds the block widget replacing a node, or null to leave the node as source. */
export type BlockBuild = (node: SyntaxNodeRef, state: EditorState) => WidgetType | null;

const builders = new Map<string, BlockBuild>();

/** Registers a block-widget builder for syntax-tree nodes named `nodeName` (replaces an earlier one). */
export function registerBlock(nodeName: string, build: BlockBuild): () => void {
  builders.set(nodeName, build);
  return () => {
    if (builders.get(nodeName) === build) builders.delete(nodeName);
  };
}

interface Range2 {
  from: number;
  to: number;
}

interface Value {
  deco: DecorationSet;
  /** Length of the syntax tree the decorations are known to cover. */
  parsedTo: number;
}

const TREE_BUDGET_MS = 25;

/** Block decorations cannot come from a plugin; line extent of a node, or null if it shares lines with other text. */
function lineExtent(state: EditorState, from: number, to: number): Range2 | null {
  const a = state.doc.lineAt(from);
  const b = state.doc.lineAt(to);
  if (state.sliceDoc(a.from, from).trim() !== "" || state.sliceDoc(to, b.to).trim() !== "") return null;
  return { from: a.from, to: b.to };
}

function collect(state: EditorState, r: Range2, out: Range<Decoration>[]): void {
  if (builders.size === 0) return;
  syntaxTree(state).iterate({
    from: r.from,
    to: r.to,
    enter(node) {
      const build = builders.get(node.name);
      if (!build) return;
      if (revealed(state, node.from, node.to)) return false;
      const ext = lineExtent(state, node.from, node.to);
      const w = ext && build(node, state);
      if (ext && w) out.push(Decoration.replace({ widget: w, block: true }).range(ext.from, ext.to));
      return false;
    },
  });
}

/** Extends `r` to the extent of every registered node and existing decoration it overlaps. */
function expand(state: EditorState, deco: DecorationSet, r: Range2): Range2 {
  let { from, to } = r;
  const doc = state.doc;
  from = doc.lineAt(Math.min(from, doc.length)).from;
  to = doc.lineAt(Math.min(to, doc.length)).to;
  for (let i = 0; i < 4; i++) {
    const [f0, t0] = [from, to];
    syntaxTree(state).iterate({
      from,
      to,
      enter(node) {
        if (!builders.has(node.name)) return;
        if (node.to >= from && node.from <= to) {
          from = Math.min(from, doc.lineAt(node.from).from);
          to = Math.max(to, doc.lineAt(node.to).to);
        }
        return false;
      },
    });
    deco.between(from, to, (f, t) => {
      from = Math.min(from, f);
      to = Math.max(to, t);
    });
    if (from === f0 && to === t0) break;
  }
  return { from, to };
}

function rebuild(state: EditorState, deco: DecorationSet, ranges: Range2[]): DecorationSet {
  for (const r of ranges) {
    if (r.to < r.from) continue;
    const x = expand(state, deco, r);
    const add: Range<Decoration>[] = [];
    collect(state, x, add);
    deco = deco.update({ filter: () => false, filterFrom: x.from, filterTo: x.to, add, sort: true });
  }
  return deco;
}

function treeLength(state: EditorState): number {
  return syntaxTree(state).length;
}

function selectionRanges(sel: { ranges: readonly Range2[] }): Range2[] {
  return sel.ranges.map((r) => ({ from: r.from, to: r.to }));
}

function create(state: EditorState): Value {
  let tree = null;
  try {
    tree = ensureSyntaxTree(state, state.doc.length, TREE_BUDGET_MS);
  } catch {
    /* language not ready: fall through to the partial tree */
  }
  const parsedTo = (tree ?? syntaxTree(state)).length;
  const add: Range<Decoration>[] = [];
  collect(state, { from: 0, to: parsedTo }, add);
  return { deco: Decoration.set(add, true), parsedTo };
}

function update(value: Value, tr: Transaction): Value {
  const state = tr.state;
  let { deco, parsedTo } = value;
  const ranges: Range2[] = [];
  if (tr.docChanged) {
    deco = deco.map(tr.changes);
    parsedTo = tr.changes.mapPos(parsedTo, -1);
    tr.changes.iterChangedRanges((_a, _b, from, to) => ranges.push({ from, to }));
  }
  // Widgets depend on the note path (relative image sources): rebuild everything.
  if (tr.startState.facet(notePath) !== state.facet(notePath)) ranges.push({ from: 0, to: state.doc.length });
  const len = treeLength(state);
  if (len > parsedTo) ranges.push({ from: parsedTo, to: len });
  parsedTo = len;
  if (tr.selection || tr.docChanged) {
    // Reveal status only changes for nodes near the old or the new selection.
    ranges.push(...selectionRanges(tr.startState.selection.map(tr.changes)), ...selectionRanges(state.selection));
  }
  if (ranges.length === 0 && deco === value.deco) return value;
  return { deco: rebuild(state, deco, ranges), parsedTo };
}

/**
 * Generic block-widget host: a StateField over the whole document (not the viewport),
 * built from the syntax tree and updated incrementally around edits, parse progress
 * and selection moves. Builders are added with `registerBlock`.
 */
export const blockField = StateField.define<Value>({
  create,
  update: (v, tr) => timed("block.update", () => update(v, tr)),
  provide: (f) => EditorView.decorations.from(f, (v) => v.deco),
});

/** Block decorations of a state, for tests. */
export function blockDecorations(state: EditorState): DecorationSet {
  return state.field(blockField).deco;
}
