import { ChangeSet, EditorSelection, type ChangeSpec, type EditorState, type TransactionSpec } from "@codemirror/state";
import { frontmatterEnd } from "./preview/parser/frontmatter";

/** Heading, quote, list or task marker at the start of a line. */
const BLOCK_MARKER = /^(#{1,6} +|>[> ]*|[-*+] +(\[[ xX]\] +)?|\d+[.)] +)/;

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
 * The transaction that wraps the selection in `open`/`close`. A cursor in the
 * frontmatter (including the initial, never-placed cursor at 0) never edits it:
 * it wraps the word at the cursor in the body or, if there is none, inserts an
 * empty pair on the first body line. Null if a non-empty range overlaps the frontmatter.
 */
export function wrapTransaction(state: EditorState, open: string, close: string): TransactionSpec | null {
  const start = bodyStart(state);
  let refused = false;
  const spec = state.changeByRange((r) => {
    let { from, to } = r;
    let lead = "";
    if (from === to) {
      if (from >= start) {
        const w = state.wordAt(from);
        if (w && w.from >= start) ({ from, to } = w);
      } else {
        from = to = start;
        if (fenceEndsDoc(state)) lead = state.lineBreak;
        else if (start < state.doc.length) {
          // Behind a block marker, so "# Title" stays a heading.
          const m = BLOCK_MARKER.exec(state.doc.lineAt(start).text);
          if (m) from = to = start + m[0].length;
        }
      }
    } else if (from < start) {
      refused = true;
      return { range: r };
    }
    const inner = state.sliceDoc(from, to);
    const a = from + lead.length + open.length;
    return {
      changes: { from, to, insert: lead + open + inner + close },
      range: EditorSelection.range(a, a + inner.length),
    };
  });
  return refused ? null : spec;
}
