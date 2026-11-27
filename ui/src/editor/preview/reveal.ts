import type { EditorState } from "@codemirror/state";

/** True if any selection range touches the lines of [from, to] (D9). */
export function revealed(state: EditorState, from: number, to: number): boolean {
  const doc = state.doc;
  const lineFrom = doc.lineAt(Math.min(from, doc.length)).from;
  const lineTo = doc.lineAt(Math.min(Math.max(to, from), doc.length)).to;
  return state.selection.ranges.some((r) => r.from <= lineTo && r.to >= lineFrom);
}
