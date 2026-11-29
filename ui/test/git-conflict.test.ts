// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EditorState } from "@codemirror/state";
import { undo } from "@codemirror/commands";
import type { SaveTransport } from "../src/editor/autosave";
import { EditorController, type GitHooks } from "../src/editor/controller";
import { registerController, unregisterController } from "../src/editor/controllers";
import { blockAt, explainConflictAt, explainSides, findConflicts, nextBlock, sideText, takeSide } from "../src/editor/conflict";
import { GitStore } from "../src/git/store";
import type { GitRepoState } from "../src/gen/GitRepoState";

Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect = () => new DOMRect();

const META = { eol: "lf", bom: false, finalNewline: true } as const;
const TWO = "intro\n<<<<<<< HEAD\nmine1\n=======\ntheirs1\n>>>>>>> origin/main\nmid\n<<<<<<< HEAD\nmine2\n=======\ntheirs2\n>>>>>>> origin/main\nend\n";
const DIFF3 = "a\n<<<<<<< HEAD\nmine\n||||||| base\norig\n=======\ntheirs\n>>>>>>> origin/main\nz\n";
const st = (t: string): EditorState => EditorState.create({ doc: t });

const repo = (over: Partial<GitRepoState> = {}): GitRepoState => ({
  root: "",
  mode: "backup",
  kind: "plain",
  branch: "main",
  ahead: 0,
  behind: 0,
  files: [{ path: "n.md", flag: "conflicted" }],
  busy: false,
  error: null,
  conflicts: ["n.md"],
  merging: true,
  ...over,
});

describe("findConflicts", () => {
  it("finds blocks and their sides", () => {
    const s = st(TWO);
    const bs = findConflicts(s);
    expect(bs.map((b) => [b.startLine, b.sepLine, b.endLine])).toEqual([
      [2, 4, 6],
      [8, 10, 12],
    ]);
    expect(sideText(s, bs[0]!, "mine")).toBe("mine1");
    expect(sideText(s, bs[0]!, "theirs")).toBe("theirs1");
    expect(bs[0]!.oursLabel).toBe("HEAD");
    expect(bs[0]!.theirsLabel).toBe("origin/main");
  });

  it("handles diff3 base sections", () => {
    const s = st(DIFF3);
    const [b] = findConflicts(s);
    expect(b!.baseLine).toBe(4);
    expect(sideText(s, b!, "mine")).toBe("mine");
    expect(sideText(s, b!, "theirs")).toBe("theirs");
    expect(explainSides(b!).join(" ")).toMatch(/Base/);
  });

  it("ignores stray markers and unfinished blocks", () => {
    expect(findConflicts(st("a\n=======\nb\n"))).toEqual([]);
    expect(findConflicts(st("<<<<<<< HEAD\nx\n=======\ny\n"))).toEqual([]);
    expect(findConflicts(st("a ======= b\n"))).toEqual([]);
  });

  it("blockAt and nextBlock", () => {
    const s = st(TWO);
    expect(blockAt(s, 0)).toBeNull();
    expect(blockAt(s, s.doc.line(3).from)?.startLine).toBe(2);
    expect(nextBlock(s, 0)?.startLine).toBe(2);
    expect(nextBlock(s, s.doc.line(7).from)?.startLine).toBe(8);
    expect(nextBlock(s, s.doc.line(13).from)?.startLine).toBe(2); // wraps
  });
});

let made: EditorController[] = [];
const store = new GitStore({ status: async () => [] });
const resolved: Array<[string, string]> = [];
const git: GitHooks = {
  store: () => store,
  markResolved: async (root, path) => {
    resolved.push([root, path]);
    store.set([repo({ files: [], conflicts: [], merging: true })]);
  },
};
const noSave: SaveTransport = { save: async (_i, v) => ({ kind: "saved", version: v, hash: "hs" }) };

function make(text: string, path = "n.md"): EditorController {
  const root = document.createElement("div");
  document.body.append(root);
  const c = new EditorController({ root, path, docId: 1, base: "h0", text, meta: META, transport: noSave, git });
  registerController(c);
  made.push(c);
  return c;
}
const btn = (c: EditorController, label: string): HTMLButtonElement =>
  [...c.banner.bar.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent!.startsWith(label))!;
const tick = (): Promise<void> => new Promise((r) => queueMicrotask(r));
const doc = (c: EditorController): string => c.view.state.sliceDoc();

beforeEach(() => {
  document.body.innerHTML = "";
  resolved.length = 0;
  store.set([]);
});
afterEach(() => {
  for (const c of made) {
    unregisterController(c);
    c.dispose();
  }
  made = [];
});

describe("takeSide", () => {
  it("replaces the block by one side, undoably", () => {
    const c = make(TWO);
    c.view.dispatch({ selection: { anchor: c.view.state.doc.line(3).from } });
    const b = blockAt(c.view.state)!;
    expect(takeSide(c.view, b, "mine")).toBe(true);
    expect(doc(c)).toBe("intro\nmine1\nmid\n<<<<<<< HEAD\nmine2\n=======\ntheirs2\n>>>>>>> origin/main\nend\n");
    undo(c.view);
    expect(doc(c)).toBe(TWO);
    takeSide(c.view, blockAt(c.view.state)!, "theirs");
    expect(doc(c)).toBe("intro\ntheirs1\nmid\n<<<<<<< HEAD\nmine2\n=======\ntheirs2\n>>>>>>> origin/main\nend\n");
  });

  it("drops the base of a diff3 block and handles an empty side and the last line", () => {
    const c = make(DIFF3);
    c.view.dispatch({ selection: { anchor: c.view.state.doc.line(3).from } });
    takeSide(c.view, blockAt(c.view.state)!, "theirs");
    expect(doc(c)).toBe("a\ntheirs\nz\n");
    const d = make("a\n<<<<<<< HEAD\n=======\nx\n>>>>>>> o");
    d.view.dispatch({ selection: { anchor: d.view.state.doc.line(3).from } });
    takeSide(d.view, blockAt(d.view.state)!, "mine");
    expect(doc(d)).toBe("a");
  });
});

describe("markers banner", () => {
  it("appears for a conflicted note with the count and upstream, and highlights the blocks", async () => {
    const c = make(TWO);
    expect(c.banner.shown).toBe(false);
    store.set([repo()]);
    await tick();
    expect(c.banner.text).toBe("Merge conflict from git pull (origin/main) — 2 conflicts");
    expect(c.bannerKind).toBe("markers");
    expect(c.saver.status).toBe("clean"); // autosave stays on
    expect(c.view.dom.querySelectorAll(".y-conflict-marker").length).toBe(6);
    expect(c.view.dom.querySelectorAll(".y-conflict-mine").length).toBe(2);
    expect(c.view.dom.querySelectorAll(".y-conflict-theirs").length).toBe(2);
  });

  it("is shown on open when git already lists the note", () => {
    store.set([repo()]);
    const c = make(TWO);
    expect(c.banner.shown).toBe(true);
  });

  it("is not shown for other notes or notes of other repos", () => {
    store.set([repo({ root: "papers", conflicts: ["n.md"] })]);
    const c = make(TWO, "n.md");
    expect(c.banner.shown).toBe(false);
    const d = make(TWO, "papers/n.md");
    expect(d.banner.shown).toBe(true);
  });

  it("Next conflict moves the cursor (Alt+N), wrapping", () => {
    store.set([repo()]);
    const c = make(TWO);
    btn(c, "Next conflict").click();
    expect(c.view.state.doc.lineAt(c.view.state.selection.main.head).number).toBe(2);
    c.banner.bar.parentElement!.dispatchEvent(new KeyboardEvent("keydown", { key: "n", altKey: true, bubbles: true }));
    expect(c.view.state.doc.lineAt(c.view.state.selection.main.head).number).toBe(8);
    btn(c, "Next conflict").click();
    expect(c.view.state.doc.lineAt(c.view.state.selection.main.head).number).toBe(2);
  });

  it("Take mine / Take theirs edit the block at the cursor and the count follows; the edit saves", async () => {
    vi.useFakeTimers();
    try {
      store.set([repo()]);
      const c = make(TWO);
      btn(c, "Next conflict").click();
      btn(c, "Take mine").click();
      expect(c.banner.text).toMatch(/— 1 conflict$/);
      expect(c.saver.dirty).toBe(true);
      btn(c, "Next conflict").click();
      btn(c, "Take theirs").click();
      expect(doc(c)).toBe("intro\nmine1\nmid\ntheirs2\nend\n");
      expect(c.banner.text).toMatch(/no markers left/);
      await vi.advanceTimersByTimeAsync(1100);
      expect(c.saver.status).toBe("clean");
    } finally {
      vi.useRealTimers();
    }
  });

  it("Take mine without the cursor in a conflict does nothing", () => {
    store.set([repo()]);
    const c = make(TWO);
    expect(c.take("mine")).toBe(false);
    expect(doc(c)).toBe(TWO);
  });

  it("Mark resolved is refused while markers remain, then stages the file and the banner goes", async () => {
    store.set([repo()]);
    const c = make(TWO);
    expect(await c.markResolved()).toBe(false);
    expect(resolved).toEqual([]);
    expect(document.body.textContent).toMatch(/2 conflicts left/);
    c.view.dispatch({ selection: { anchor: c.view.state.doc.line(3).from } });
    c.take("mine");
    c.view.dispatch({ selection: { anchor: c.view.state.doc.line(5).from } });
    c.take("theirs");
    expect(await c.markResolved()).toBe(true);
    expect(resolved).toEqual([["", "n.md"]]);
    expect(c.banner.shown).toBe(false);
    await tick();
    expect(c.view.dom.querySelectorAll(".y-conflict-marker").length).toBe(0);
  });

  it("a git error from Mark resolved is shown, the banner stays", async () => {
    store.set([repo()]);
    const c = make("clean text\n");
    const failing: GitHooks = { store: () => store, markResolved: async () => Promise.reject({ kind: "git", message: "not a conflicted file" }) };
    const root = document.createElement("div");
    document.body.append(root);
    const d = new EditorController({ root, path: "n.md", docId: 2, base: "h0", text: "ok\n", meta: META, transport: noSave, git: failing });
    made.push(d);
    expect(await d.markResolved()).toBe(false);
    expect(document.querySelector(".y-toast-error")?.textContent).toMatch(/not a conflicted file/);
    expect(d.banner.shown).toBe(true);
    void c;
  });

  it("an external-change banner takes precedence and the markers banner returns afterwards", async () => {
    store.set([repo()]);
    const c = make(TWO);
    c.view.dispatch({ changes: { from: 0, insert: "x" } });
    c.onDocChanged("h9", "different\n");
    expect(c.bannerKind).toBe("conflict");
    await c.keepMine();
    expect(c.bannerKind).toBe("markers");
  });
});

describe("explanation card", () => {
  it("opens from the keyboard command path and names mine, theirs and base", async () => {
    store.set([repo()]);
    const c = make(DIFF3);
    await tick();
    c.view.dispatch({ selection: { anchor: c.view.state.doc.line(3).from } });
    expect(explainConflictAt(c.view)).toBe(true);
    const card = document.querySelector(".y-conflict-card")!;
    expect(card.textContent).toMatch(/Mine: your local text \(HEAD\)/);
    expect(card.textContent).toMatch(/Theirs: the remote text \(origin\/main\)/);
    expect(card.textContent).toMatch(/Base:/);
    [...card.querySelectorAll("button")].find((b) => b.textContent === "Take theirs")!.click();
    expect(doc(c)).toBe("a\ntheirs\nz\n");
  });

  it("is not available outside a conflicted note", () => {
    const c = make(TWO);
    expect(explainConflictAt(c.view)).toBe(false);
  });
});
