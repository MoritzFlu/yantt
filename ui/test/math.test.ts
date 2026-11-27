// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { buildDecorations } from "../src/editor/preview/engine";
import { blockDecorations } from "../src/editor/preview/block";
import { clearMathCache, mathRenderCount, renderMath } from "../src/editor/preview/syntax/math";
import type { DocMeta } from "../src/gen";

const meta = { eol: "lf", bom: false } as unknown as DocMeta;
const views: EditorView[] = [];
function mk(text: string, sel: number = text.length): EditorView {
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta, () => {});
  views.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  v.dispatch({ selection: EditorSelection.cursor(sel) });
  return v;
}
afterEach(() => {
  while (views.length) views.pop()!.destroy();
});

function nodes(v: EditorView, name: string): string[] {
  const out: string[] = [];
  syntaxTree(v.state).iterate({
    enter(n) {
      if (n.name === name) out.push(v.state.sliceDoc(n.from, n.to));
    },
  });
  return out;
}
function blocks(v: EditorView): { from: number; to: number }[] {
  const out: { from: number; to: number }[] = [];
  const it = blockDecorations(v.state).iter();
  for (; it.value; it.next()) out.push({ from: it.from, to: it.to });
  return out;
}
function inlineWidgets(v: EditorView): number {
  const b = buildDecorations(v.state, [{ from: 0, to: v.state.doc.length }]);
  let n = 0;
  for (const it = b.decorations.iter(); it.value; it.next()) if (it.value.spec.widget) n++;
  return n;
}

describe("math parser", () => {
  it("inline $x$ is math, prices are not", () => {
    expect(nodes(mk("a $x$ b"), "InlineMath")).toEqual(["$x$"]);
    expect(nodes(mk("$5 and $10"), "InlineMath")).toEqual([]);
    expect(nodes(mk("costs $ 5 $ here"), "InlineMath")).toEqual([]);
    expect(nodes(mk("$a$1 end"), "InlineMath")).toEqual([]);
    expect(nodes(mk("$a_1 + b_2$ and $c$"), "InlineMath")).toEqual(["$a_1 + b_2$", "$c$"]);
  });
  it("code and escapes win", () => {
    expect(nodes(mk("`$x$`"), "InlineMath")).toEqual([]);
    expect(nodes(mk("\\$x$"), "InlineMath")).toEqual([]);
    expect(nodes(mk("$a\\$b$"), "InlineMath")).toEqual(["$a\\$b$"]);
  });
  it("display math may span lines", () => {
    expect(nodes(mk("$$\na\n+b\n$$\n\ntext"), "BlockMath")).toEqual(["$$\na\n+b\n$$"]);
    expect(nodes(mk("$$x^2$$\n\ntext"), "BlockMath")).toEqual(["$$x^2$$"]);
    expect(nodes(mk("para\n$$\nx\n$$"), "BlockMath")).toEqual(["$$\nx\n$$"]);
  });
  it("unclosed display math stops at a blank line", () => {
    const v = mk("$$\nx\n\nrest $y$");
    expect(nodes(v, "BlockMath")).toEqual(["$$\nx"]);
    expect(nodes(v, "InlineMath")).toEqual(["$y$"]);
    expect(blocks(v)).toHaveLength(0);
  });
});

describe("math rendering", () => {
  it("caches renders", () => {
    clearMathCache();
    const a = mathRenderCount();
    renderMath("e^{i\\pi}", false);
    renderMath("e^{i\\pi}", false);
    renderMath("e^{i\\pi}", true);
    expect(mathRenderCount() - a).toBe(2);
    expect(renderMath("x", false).querySelector(".katex")).not.toBeNull();
  });
  it("malformed tex yields an error element without throwing", () => {
    const el = renderMath("\\frac{", false);
    expect(el.classList.contains("y-math-error")).toBe(true);
    expect(el.textContent).toBe("\\frac{");
    expect(el.title).not.toBe("");
  });
});

describe("math widgets", () => {
  const doc = "first $x$ line\n\n$$\na^2\n$$\n\nlast $y$";

  it("shows widgets away from the cursor, source on the cursor line", () => {
    const v = mk(doc, doc.length); // on "last $y$"
    expect(inlineWidgets(v)).toBe(1); // only $x$
    expect(blocks(v)).toEqual([{ from: 16, to: 25 }]);
    expect(v.dom.querySelector(".y-math-display .katex")).not.toBeNull();
    v.dispatch({ selection: EditorSelection.cursor(18) }); // inside the block
    expect(blocks(v)).toHaveLength(0);
    expect(v.dom.querySelector(".y-math-display")).toBeNull();
    v.dispatch({ selection: EditorSelection.cursor(3) }); // first line
    expect(inlineWidgets(v)).toBe(1); // only $y$
    expect(blocks(v)).toHaveLength(1);
  });

  it("never changes document text", () => {
    const v = mk(doc, 0);
    v.dispatch({ selection: EditorSelection.cursor(18) });
    v.dispatch({ selection: EditorSelection.cursor(doc.length) });
    expect(v.state.doc.toString()).toBe(doc);
  });

  it("maps the block through edits above and keeps it consistent", () => {
    const v = mk(doc, doc.length);
    v.dispatch({ changes: { from: 0, insert: "new line\n\n" }, selection: EditorSelection.cursor(v.state.doc.length + 10) });
    expect(blocks(v)).toEqual([{ from: 26, to: 35 }]);
    expect(v.state.sliceDoc(26, 35)).toBe("$$\na^2\n$$");
    // Edit inside the block, then leave: re-rendered once with new tex.
    v.dispatch({ selection: EditorSelection.cursor(30) });
    v.dispatch({ changes: { from: 30, to: 31, insert: "b" } });
    v.dispatch({ selection: EditorSelection.cursor(v.state.doc.length) });
    expect(blocks(v)).toEqual([{ from: 26, to: 35 }]);
    expect(v.dom.querySelector(".y-math-display")?.textContent).toContain("b");
    // Breaking the block removes the widget.
    v.dispatch({ changes: { from: 33, to: 35, insert: "" } });
    expect(blocks(v)).toHaveLength(0);
  });

  it("renders malformed block math as an error widget", () => {
    const v = mk("$$\n\\frac{\n$$\n\nend");
    expect(blocks(v)).toHaveLength(1);
    expect(v.dom.querySelector(".y-math-error")).not.toBeNull();
  });
});
