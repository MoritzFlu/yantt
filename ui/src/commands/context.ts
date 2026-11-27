import { dispatch, onCoreEvent } from "../ipc";
import { activeEditor } from "../editor/controllers";

export interface ContextSnapshot {
  path: string | null;
  selection: string | null;
  cursorLine: number | null;
}

/** The active note, its selected text (null if empty) and the 1-based cursor line. */
export function contextSnapshot(): ContextSnapshot {
  const c = activeEditor();
  if (!c) return { path: null, selection: null, cursorLine: null };
  const st = c.view.state;
  const r = st.selection.main;
  return {
    path: c.path,
    selection: r.empty ? null : st.sliceDoc(r.from, r.to),
    cursorLine: st.doc.lineAt(r.head).number,
  };
}

/** Answers every `contextRequest` from the core with a `contextReply` (empty fields when no note is active). */
export function installContextReplies(): () => void {
  return onCoreEvent((e) => {
    if (e.type !== "contextRequest") return;
    const s = contextSnapshot();
    dispatch({ type: "contextReply", data: { id: e.data.id, ...s } }).catch((err) => console.warn("contextReply failed", err));
  });
}
