import { Transaction } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { isolateHistory } from "@codemirror/commands";
import type { Recovery } from "../gen/Recovery";
import { clockTime } from "../util/time";
import type { Banner, BannerSpec } from "./banner";
import { changedRegion, unifiedDiff } from "./diff";
import type { ChangeOrigin } from "../gen/ChangeOrigin";
import { addExternalMarks, markInfo } from "./marks";

/**
 * Marks the lines of the editor text that differ from `seen` (what the user last saw on disk).
 * `origin` explains the change; without one it is an external process (never guessed).
 */
export function markSeenChanges(view: EditorView, seen: string, origin?: ChangeOrigin | null): void {
  const state = view.state;
  const old = state.toText(seen).toJSON();
  const r = changedRegion(old, state.doc.toJSON());
  if (r.endB <= r.start) return; // nothing added or changed (pure deletion has no text to mark)
  const from = state.doc.line(r.start + 1).from;
  const to = state.doc.line(r.endB).to;
  if (origin?.kind === "local") return; // the user's own action (triage, rename): not a change to look at
  const o = origin ?? { kind: "external", op: null, client: null, at: 0 };
  const prev = r.endA > r.start ? old.slice(r.start, r.endA).join(state.lineBreak) : null;
  addExternalMarks(view, [{ from, to, info: markInfo(o, prev, state.sliceDoc(from, to)) }]);
}

/** Replaces the whole editor text as one separate undo step. */
export function replaceAll(view: EditorView, text: string): void {
  const state = view.state;
  if (state.sliceDoc() === text) return;
  view.dispatch({
    changes: { from: 0, to: state.doc.length, insert: text },
    annotations: [Transaction.addToHistory.of(true), isolateHistory.of("full")],
  });
}

/** Banner content for a recovery offer, and the diff of the recovered text against the editor text. */
export function recoveryBanner(
  rec: Recovery,
  view: EditorView,
  banner: Banner,
  on: { restore: () => void; discard: () => void },
): { spec: BannerSpec; diff: () => string[] } {
  return {
    spec: {
      text: `Recovered unsaved text from ${clockTime(rec.ts)} (the app closed unexpectedly)`,
      hint: "Restore puts it back in the editor, Discard drops it. Esc returns to the editor.",
      actions: [
        { label: "Restore", key: "r", run: on.restore },
        { label: "Show changes", key: "d", run: () => banner.toggleDiff() },
        { label: "Discard", key: "x", run: on.discard },
      ],
    },
    diff: () => unifiedDiff(view.state.toText(rec.text).toJSON(), view.state.doc.toJSON()),
  };
}
