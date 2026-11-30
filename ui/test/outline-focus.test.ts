// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { ensureSyntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { headingAt, headingsOf, OutlineView } from "../src/views/outline";
import { focusModeOn, paragraphLines, toggleFocusMode, toggleTypewriter, typewriterOn } from "../src/editor/focus";
import { reflowChanges, reflowSelection } from "../src/commands/reflow";
import { setActiveController } from "../src/editor/controllers";
import type { EditorController } from "../src/editor/controller";
import type { DocMeta } from "../src/gen";

const meta = (eol: string): DocMeta => ({ eol, bom: false }) as unknown as DocMeta;
const open: EditorView[] = [];
function mk(text: string, eol = "lf"): EditorView {
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta(eol), () => {});
  open.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  return v;
}
afterEach(() => {
  setActiveController(null);
  while (open.length) open.pop()!.destroy();
  document.body.textContent = "";
  vi.useRealTimers();
});

const NOTE = "# One\n\ntext\n\n## Two ##\n\nmore\n\n```\n# not a heading\n```\n\nSetext\n======\n\n### Three\n";

describe("headings", () => {
  it("extracts ATX and Setext headings, not code", () => {
    const v = mk(NOTE);
    expect(headingsOf(v.state).map((h) => [h.level, h.text])).toEqual([
      [1, "One"],
      [2, "Two"],
      [1, "Setext"],
      [3, "Three"],
    ]);
  });
  it("finds the heading containing a position", () => {
    const hs = headingsOf(mk(NOTE).state);
    expect(headingAt(hs, 0)).toBe(0);
    expect(headingAt(hs, NOTE.indexOf("more"))).toBe(1);
    expect(headingAt(hs, NOTE.length)).toBe(3);
    expect(headingAt([], 5)).toBe(-1);
  });
});

describe("outline view", () => {
  function mount(v: EditorView): { o: OutlineView; el: HTMLElement } {
    setActiveController({ view: v } as unknown as EditorController);
    const o = new OutlineView();
    const el = document.body.appendChild(document.createElement("div"));
    o.mount(el);
    return { o, el };
  }
  const items = (el: HTMLElement): HTMLElement[] => [...el.querySelectorAll<HTMLElement>(".y-outline-item")];

  it("lists headings and highlights the one holding the cursor", () => {
    const v = mk(NOTE);
    const { o, el } = mount(v);
    expect(items(el).map((b) => b.textContent)).toEqual(["One", "Two", "Setext", "Three"]);
    v.dispatch({ selection: EditorSelection.cursor(NOTE.indexOf("more")) });
    expect(items(el)[1]!.classList.contains("y-current")).toBe(true);
    expect(o.currentIndex).toBe(1);
    o.dispose();
  });

  it("updates after a debounce on doc change", () => {
    vi.useFakeTimers();
    const v = mk("# A\n");
    const { o, el } = mount(v);
    v.dispatch({ changes: { from: v.state.doc.length, insert: "\n## B\n" } });
    expect(items(el)).toHaveLength(1);
    vi.advanceTimersByTime(160);
    expect(items(el).map((b) => b.textContent)).toEqual(["A", "B"]);
    o.dispose();
  });

  it("click jumps to the heading line start and focuses the editor", () => {
    const v = mk(NOTE);
    const { o, el } = mount(v);
    const focus = vi.spyOn(v, "focus");
    items(el)[3]!.click();
    expect(v.state.selection.main.head).toBe(NOTE.indexOf("### Three"));
    expect(focus).toHaveBeenCalled();
    o.dispose();
  });

  it("arrow keys move, Enter jumps", () => {
    const v = mk(NOTE);
    const { o, el } = mount(v);
    const list = items(el);
    list[0]!.focus();
    list[0]!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true }));
    expect(document.activeElement).toBe(list[1]);
    list[1]!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    expect(v.state.selection.main.head).toBe(NOTE.indexOf("## Two"));
    o.dispose();
  });

  it("shows a message without headings or editor", () => {
    setActiveController(null);
    const o = new OutlineView();
    const el = document.body.appendChild(document.createElement("div"));
    o.mount(el);
    expect(el.querySelector(".y-outline")!.textContent).toBe("No note open");
    o.dispose();
  });
});

describe("focus mode", () => {
  const TEXT = "one\ntwo\n\nthree\nfour\n\nfive";
  const dimmed = (v: EditorView): string[] =>
    [...v.dom.querySelectorAll(".cm-line")].filter((l) => l.classList.contains("y-dim")).map((l) => l.textContent ?? "");

  it("finds the paragraph around a position", () => {
    const v = mk(TEXT);
    expect(paragraphLines(v.state, 0)).toEqual([1, 2]);
    expect(paragraphLines(v.state, TEXT.indexOf("four"))).toEqual([4, 5]);
    expect(paragraphLines(v.state, 7)).toEqual([1, 2]);
  });

  it("dims other paragraphs, follows the cursor and turns off", () => {
    const v = mk(TEXT);
    v.dispatch({ selection: EditorSelection.cursor(0) });
    expect(toggleFocusMode(v)).toBe(true);
    expect(focusModeOn(v.state)).toBe(true);
    expect(v.dom.classList.contains("y-focus")).toBe(true);
    expect(dimmed(v)).toEqual(["", "three", "four", "", "five"]);
    v.dispatch({ selection: EditorSelection.cursor(TEXT.indexOf("four")) });
    expect(dimmed(v)).toEqual(["one", "two", "", "", "five"]);
    expect(toggleFocusMode(v)).toBe(false);
    expect(v.dom.classList.contains("y-focus")).toBe(false);
    expect(dimmed(v)).toEqual([]);
    expect(toggleFocusMode(v)).toBe(true);
  });

  it("typewriter is a separate toggle, off by default", () => {
    const v = mk(TEXT);
    expect(typewriterOn(v.state)).toBe(false);
    expect(toggleTypewriter(v)).toBe(true);
    expect(focusModeOn(v.state)).toBe(false);
    expect(toggleTypewriter(v)).toBe(false);
    expect(typewriterOn(v.state)).toBe(false);
  });
});

describe("reflow command", () => {
  const apply = (v: EditorView): string => v.state.sliceDoc();

  it("reflows the paragraph at the cursor only", () => {
    const text = "First one. Second one.\nstill second.\n\nOther one. Another.\n";
    const v = mk(text);
    v.dispatch({ selection: EditorSelection.cursor(2) });
    expect(reflowSelection(v)).toBeGreaterThan(0);
    expect(apply(v)).toBe("First one.\nSecond one. still second.\n\nOther one. Another.\n");
  });

  it("reflows a selection and is one undoable step", async () => {
    const { undo } = await import("@codemirror/commands");
    const text = "A b. C d.\n\nE f. G h.\n";
    const v = mk(text);
    v.dispatch({ selection: EditorSelection.range(0, text.length) });
    reflowSelection(v);
    expect(apply(v)).toBe("A b.\nC d.\n\nE f.\nG h.\n");
    undo(v);
    expect(apply(v)).toBe(text);
  });

  it("uses the document's line separator (CRLF)", () => {
    const text = "A b. C d.\r\nE f.\r\n\r\nX y. Z.\r\n";
    const v = mk(text, "crlf");
    expect(v.state.lineBreak).toBe("\r\n");
    v.dispatch({ selection: EditorSelection.cursor(0) });
    reflowSelection(v);
    expect(apply(v)).toBe("A b.\r\nC d.\r\nE f.\r\n\r\nX y. Z.\r\n");
    expect(v.state.doc.toString().includes("\r")).toBe(false);
    // idempotent
    expect(reflowChanges(v.state)).toEqual([]);
  });

  it("refuses a CRLF document with lone LF inside a line", () => {
    const v = mk("a. b\nc\r\nd\r\n", "crlf");
    expect(reflowChanges(v.state)).toBeNull();
  });
});

void EditorView;
