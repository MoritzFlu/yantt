import { ChangeSet, EditorSelection, type ChangeSpec, type EditorState, type TransactionSpec } from "@codemirror/state";
import { frontmatterEnd } from "./preview/parser/frontmatter";

/**
 * Offset of the first body line: 0 without frontmatter, else just after the line
 * break that ends the closing fence (the document length if no body line exists).
 */
export function bodyStart(state: EditorState): number {
  const end = frontmatterEnd(state.doc.toString());
  if (end < 0) return 0;
  return Math.min(end + 1, state.doc.length);
}

/** Whether the closing fence is the last line of the document (no line break after it). */
function fenceEndsDoc(state: EditorState): boolean {
  const s = bodyStart(state);
  return s > 0 && s === state.doc.length && state.doc.sliceString(s - 1, s) !== "\n";
}

/** Moves a position in `[0, frontmatterEnd]` to the first body line (D91); other positions stay. */
export function safeInsertPos(state: EditorState, pos: number): number {
  return Math.max(pos, bodyStart(state));
}

/**
 * An insertion of `text` at `pos` that cannot land in or before the frontmatter.
 * If the fence is the last line, the insertion starts on a new line.
 */
export function safeInsert(state: EditorState, pos: number, text: string): { from: number; insert: string } {
  const at = safeInsertPos(state, pos);
  return { from: at, insert: at === pos || !fenceEndsDoc(state) ? text : state.lineBreak + text };
}

/** Whether any change of `changes` touches the frontmatter block (insertions at or inside it included). */
export function touchesFrontmatter(state: EditorState, changes: ChangeSpec): boolean {
  const start = bodyStart(state);
  if (start === 0) return false;
  let hit = false;
  ChangeSet.of(changes, state.doc.length, state.lineBreak).iterChangedRanges((fromA) => {
    if (fromA < start) hit = true;
  });
  return hit;
}

/**
 * The transaction that wraps the selection in `open`/`close`. An empty selection wraps the word
 * at the cursor in the body; with no such word (also a cursor in or before the frontmatter,
 * including the initial, never-placed cursor at 0) it is "empty": nothing is inserted.
 * Null if a non-empty range overlaps the frontmatter.
 */
export function wrapTransaction(state: EditorState, open: string, close: string): TransactionSpec | "empty" | null {
  const start = bodyStart(state);
  let refused = false;
  let empty = false;
  const spec = state.changeByRange((r) => {
    let { from, to } = r;
    if (from === to) {
      const w = from >= start ? state.wordAt(from) : null;
      if (!w || w.from < start) {
        empty = true;
        return { range: r };
      }
      ({ from, to } = w);
    } else if (from < start) {
      refused = true;
      return { range: r };
    }
    const inner = state.sliceDoc(from, to);
    const a = from + open.length;
    return {
      changes: { from, to, insert: open + inner + close },
      range: EditorSelection.range(a, a + inner.length),
    };
  });
  if (refused) return null;
  return empty ? "empty" : spec;
}
