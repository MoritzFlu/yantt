// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorFixture } from "./support/editor-fixture";
import { wrapColour, wrapSelection } from "../src/commands/format";
import { reflowChanges } from "../src/commands/reflow";
import { handleDrop } from "../src/commands/drop";
import { setInvoke } from "../src/ipc";
import { setActiveController } from "../src/editor/controllers";
import { EditorState } from "@codemirror/state";

const fx = new EditorFixture();
afterEach(() => {
  fx.disposeAll();
  document.body.innerHTML = "";
  setActiveController(null);
});

const FM = "---\ntitle: x\n---\n";
const DOC = `${FM}body text\n`;

function mk(text: string, sel: number | [number, number]) {
  const c = fx.make({ text });
  const [a, b] = typeof sel === "number" ? [sel, sel] : sel;
  c.view.dispatch({ selection: EditorSelection.range(a, b) });
  return c.view;
}

describe("0.1 frontmatter-safe insertion", () => {
  it("highlight with the initial cursor at 0 inserts nothing and toasts", () => {
    const v = mk(DOC, 0);
    wrapSelection(v, "==", "==");
    expect(v.state.doc.toString()).toBe(DOC);
    expect(document.querySelector(".y-toast")?.textContent).toBe("Select text to highlight");
  });

  it("colour with the cursor at 0 inserts nothing and toasts", () => {
    const v = mk(DOC, 0);
    wrapColour(v, "red");
    expect(v.state.doc.toString()).toBe(DOC);
    expect(document.querySelector(".y-toast")?.textContent).toBe("Select text to highlight");
  });

  it("an empty cursor in a word wraps the word", () => {
    const v = mk(DOC, FM.length + 2);
    wrapSelection(v, "==", "==");
    expect(v.state.doc.toString()).toBe(`${FM}==body== text\n`);
  });

  it("an empty cursor between spaces inserts nothing", () => {
    const v = mk("a  b", 2);
    wrapSelection(v, "==", "==");
    expect(v.state.doc.toString()).toBe("a  b");
  });

  it("a ranged selection still wraps", () => {
    const v = mk(DOC, [FM.length, FM.length + 4]);
    wrapSelection(v, "==", "==");
    expect(v.state.doc.toString()).toBe(`${FM}==body== text\n`);
  });

  it("a range overlapping the frontmatter is refused", () => {
    const v = mk(DOC, [2, FM.length + 4]);
    wrapSelection(v, "==", "==");
    expect(v.state.doc.toString()).toBe(DOC);
  });

  it("a note that is only frontmatter is not edited", () => {
    const v = mk("---\nt: 1\n---", 0);
    wrapSelection(v, "==", "==");
    expect(v.state.doc.toString()).toBe("---\nt: 1\n---");
  });

  it("a document without frontmatter is unchanged in behaviour", () => {
    const v = mk("hello world", 0);
    v.dispatch({ selection: EditorSelection.range(0, 5) });
    wrapSelection(v, "==", "==");
    expect(v.state.doc.toString()).toBe("==hello== world");
    const w = mk("---\nnot closed\ntext", 0);
    wrapSelection(w, "==", "==");
    expect(w.state.doc.toString()).toBe("---\nnot closed\ntext");
  });

  it("reflow with the cursor in the frontmatter never edits it", () => {
    const text = "---\ntitle: One. Two. Three.\n---\nbody\n";
    const st = EditorState.create({ doc: text, selection: { anchor: 8 } });
    const ch = reflowChanges(st);
    expect(ch).not.toBeNull();
    const out = ch!.length;
    expect(out).toBe(0);
  });

  it("drop at offset 0 lands after the frontmatter", async () => {
    const c = fx.make({ text: DOC });
    setActiveController(c);
    c.view.posAtCoords = () => 0;
    setInvoke(async () => ({
      type: "dropped",
      data: { items: [{ kind: "image", name: "cat.png", abs: "/tmp/cat.png", path: "assets/cat.png", size: 10, error: null }] },
    }));
    await handleDrop(["/tmp/cat.png"], 0, 0);
    const s = c.view.state.doc.toString();
    expect(s.startsWith(FM)).toBe(true);
    expect(s).toContain("![cat](assets/cat.png)");
  });
});

describe("helpers", async () => {
  const { safeInsert, safeInsertPos, touchesFrontmatter } = await import("../src/editor/safe-insert");
  const st = (t: string) => EditorState.create({ doc: t });
  it("moves positions in the frontmatter to the first body line", () => {
    expect(safeInsertPos(st(DOC), 0)).toBe(FM.length);
    expect(safeInsertPos(st(DOC), FM.length - 1)).toBe(FM.length);
    expect(safeInsertPos(st(DOC), FM.length + 3)).toBe(FM.length + 3);
    expect(safeInsertPos(st("plain"), 0)).toBe(0);
    expect(safeInsert(st("---\na: 1\n---"), 0, "x")).toEqual({ from: 12, insert: "\nx" });
  });
  it("detects changes that touch the frontmatter", () => {
    expect(touchesFrontmatter(st(DOC), { from: 0, insert: "x" })).toBe(true);
    expect(touchesFrontmatter(st(DOC), { from: 5, to: 8, insert: "" })).toBe(true);
    expect(touchesFrontmatter(st(DOC), { from: FM.length, insert: "x" })).toBe(false);
    expect(touchesFrontmatter(st("plain"), { from: 0, insert: "x" })).toBe(false);
  });
});
