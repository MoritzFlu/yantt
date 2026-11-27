import { Transaction } from "@codemirror/state";
import type { EditorView } from "@codemirror/view";
import { isolateHistory } from "@codemirror/commands";
import type { Recovery } from "../gen/Recovery";
import { relativeTime } from "../util/time";
import type { Banner, BannerSpec } from "./banner";
import { changedRegion, unifiedDiff } from "./diff";
import { addExternalMarks } from "./marks";

/** Marks the lines of the editor text that differ from `seen` (what the user last saw on disk). */
export function markSeenChanges(view: EditorView, seen: string): void {
  const state = view.state;
  const r = changedRegion(state.toText(seen).toJSON(), state.doc.toJSON());
  if (r.endB <= r.start) return; // nothing added or changed (pure deletion has no text to mark)
  addExternalMarks(view, [{ from: state.doc.line(r.start + 1).from, to: state.doc.line(r.endB).to }]);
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
      text: `Unsaved changes from ${relativeTime(rec.ts)} were recovered`,
      actions: [
        { label: "Restore", key: "r", run: on.restore },
        { label: "Show changes", key: "d", run: () => banner.toggleDiff() },
        { label: "Discard", key: "x", run: on.discard },
      ],
    },
    diff: () => unifiedDiff(view.state.toText(rec.text).toJSON(), view.state.doc.toJSON()),
  };
}
