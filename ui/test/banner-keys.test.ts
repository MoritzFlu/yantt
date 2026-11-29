// @vitest-environment jsdom
// D42: one Alt letter per banner action, the same everywhere; unique within a banner.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installCoreEvents } from "../src/editor/controllers";
import { emitCoreEvent } from "../src/ipc";
import { GitStore } from "../src/git/store";
import { bannerLabels, EditorFixture, repo } from "./support/editor-fixture";
import type { EditorController } from "../src/editor/controller";

const TABLE: Record<string, string> = {
  Reload: "R",
  "Keep mine": "K",
  "Show changes": "D",
  Restore: "E",
  Discard: "X",
  "Mark resolved": "V",
  "Next conflict": "N",
  "Take mine": "M",
  "Take theirs": "T",
  "Save again": "S",
  Close: "C",
};

const fx = new EditorFixture();
const store = new GitStore({ status: async () => [] });
const MARKS = "x\n<<<<<<< HEAD\nm\n=======\nt\n>>>>>>> o\n";

/** The (label, key) pairs shown by the banner of `c`. */
function keys(c: EditorController): Array<[string, string]> {
  return bannerLabels(c).map((l) => {
    const m = /^(.*) \(Alt\+(.)\)$/.exec(l)!;
    return [m[1]!, m[2]!];
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  document.body.innerHTML = "";
  installCoreEvents();
  store.set([]);
});
afterEach(() => {
  fx.disposeAll();
  vi.useRealTimers();
});

describe("banner keys (D42)", () => {
  it("every banner uses the table's letters, each at most once", () => {
    const banners: EditorController[] = [];
    // markers
    store.set([repo()]);
    banners.push(fx.make({ docId: 1, text: MARKS, git: { store: () => store, markResolved: async () => undefined } }));
    // conflict (unsaved edits meet a disk change)
    const dirty = fx.make({ docId: 2 });
    dirty.view.dispatch({ changes: { from: 0, insert: "X" } });
    emitCoreEvent({ type: "docChanged", data: { id: 2, hash: "h2", text: "other\n", origin: { kind: "external", op: null, client: null, at: 1 } } });
    banners.push(dirty);
    // binary
    const bin = fx.make({ docId: 3 });
    bin.view.dispatch({ changes: { from: 0, insert: "X" } });
    emitCoreEvent({ type: "docChanged", data: { id: 3, hash: "h2", text: null, origin: { kind: "external", op: null, client: null, at: 1 } } });
    banners.push(bin);
    // missing
    const gone = fx.make({ docId: 4 });
    emitCoreEvent({ type: "docMissing", data: { id: 4 } });
    banners.push(gone);
    // recovery
    banners.push(fx.make({ docId: 5, recovery: { text: "r\n", base: "h1", baseMatchesDisk: true, ts: 1 } }));
    // changes since you looked
    const seen = fx.make({ docId: 6, text: "a\nB\n", seenText: "a\nb\n", seenOrigin: { kind: "socket", op: "replace", client: "x", at: 1 } });
    seen.showAllChanges();
    banners.push(seen);

    const shown = new Set<string>();
    for (const c of banners) {
      const ks = keys(c);
      expect(ks.length, c.bannerKind).toBeGreaterThan(0);
      for (const [label, key] of ks) {
        expect(TABLE[label], `${c.bannerKind}: ${label}`).toBe(key);
        shown.add(label);
      }
      expect(new Set(ks.map((k) => k[1])).size, `${c.bannerKind} keys are unique`).toBe(ks.length);
    }
    // The test reached every action of the table except the ones of states it did not build.
    expect([...shown].sort()).toEqual(["Close", "Discard", "Keep mine", "Mark resolved", "Next conflict", "Reload", "Restore", "Save again", "Show changes", "Take mine", "Take theirs"].sort());
  });

  it("Alt+E restores a recovery (Alt+R does not)", async () => {
    const c = fx.make({ docId: 7, recovery: { text: "r\nb\n", base: "h1", baseMatchesDisk: true, ts: 1 } });
    c.banner.bar.parentElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "r", altKey: true, bubbles: true }));
    expect(c.bannerKind).toBe("recovery");
    c.banner.bar.parentElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "e", altKey: true, bubbles: true }));
    await vi.advanceTimersByTimeAsync(0);
    expect(c.view.state.sliceDoc()).toBe("r\nb\n");
  });

  it("Alt+V marks the note resolved", async () => {
    const marked: string[] = [];
    store.set([repo()]);
    const c = fx.make({ docId: 9, text: "clean\n", git: { store: () => store, markResolved: async (_r, p) => void marked.push(p) } });
    c.banner.bar.parentElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "v", altKey: true, bubbles: true }));
    await vi.advanceTimersByTimeAsync(0);
    expect(marked).toEqual(["n.md"]);
  });

  it("the recovery banner has no hint line that only repeats its buttons", () => {
    const c = fx.make({ docId: 8, recovery: { text: "r\n", base: "h1", baseMatchesDisk: true, ts: 1 } });
    expect(c.banner.bar.querySelector(".y-banner-hint")).toBeNull();
  });
});
