// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { ensureSyntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { buildDecorations } from "../src/editor/preview/engine";
import { livePreview } from "../src/editor/preview";
import type { DocMeta } from "../src/gen";

const meta = { eol: "lf", bom: false } as unknown as DocMeta;
const views: EditorView[] = [];
const DOC = "# T\n\n```python\nprint(1)\n```\n\nafter\n";
function mk(text: string, sel: number): EditorView {
  livePreview();
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta, () => {});
  views.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  v.dispatch({ selection: EditorSelection.cursor(sel) });
  return v;
}
afterEach(() => {
  while (views.length) views.pop()!.destroy();
});
function replaced(v: EditorView): { text: string; lang: string | null }[] {
  const b = buildDecorations(v.state, [{ from: 0, to: v.state.doc.length }]);
  const out: { text: string; lang: string | null }[] = [];
  for (const it = b.decorations.iter(); it.value; it.next()) {
    const spec = it.value.spec as { widget?: { lang?: string } };
    if (it.value.point && it.to > it.from) out.push({ text: v.state.sliceDoc(it.from, it.to), lang: spec.widget?.lang ?? null });
  }
  return out;
}

describe("code fences in live preview", () => {
  it("hide the backticks and show the language as a label while the cursor is elsewhere", () => {
    const v = mk(DOC, DOC.length);
    const r = replaced(v);
    expect(r).toContainEqual({ text: "```python", lang: "python" });
    expect(r).toContainEqual({ text: "```", lang: null });
    expect(v.state.doc.toString()).toBe(DOC);
  });

  it("show the raw fences when the cursor is inside the block", () => {
    const v = mk(DOC, DOC.indexOf("print"));
    expect(replaced(v).filter((x) => x.text.startsWith("```"))).toEqual([]);
  });

  it("a fence without a language is just hidden", () => {
    const d = "```\ncode\n```\n\nx\n";
    const v = mk(d, d.length);
    expect(replaced(v).map((x) => x.text)).toEqual(["```", "```"]);
  });
});
