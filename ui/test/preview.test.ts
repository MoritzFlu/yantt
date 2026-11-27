// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { cursorCharLeft, cursorCharRight } from "@codemirror/commands";
import { Decoration } from "@codemirror/view";
import { ensureSyntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { buildDecorations } from "../src/editor/preview/engine";
import { hoverAt } from "../src/editor/preview/hover";
import { blocks, hovers, syntaxes } from "../src/registry";
import { livePreview } from "../src/editor/preview";
import type { DocMeta, Eol } from "../src/gen";

const meta = (eol: Eol): DocMeta => ({ eol, bom: false }) as unknown as DocMeta;
const views: EditorView[] = [];
function mk(text: string, eol: Eol = "lf", sel?: number): EditorView {
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta(eol), () => {});
  views.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  v.dispatch({ selection: EditorSelection.cursor(Math.min(sel ?? Infinity, v.state.doc.length)) });
  return v;
}
afterEach(() => {
  while (views.length) views.pop()!.destroy();
});

function ranges(v: EditorView) {
  const b = buildDecorations(v.state, [{ from: 0, to: v.state.doc.length }]);
  const out: { from: number; to: number; cls: string; replace: boolean }[] = [];
  const it = b.decorations.iter();
  for (; it.value; it.next()) {
    out.push({ from: it.from, to: it.to, cls: (it.value.spec.class as string) ?? "", replace: !!it.value.point && it.to > it.from });
  }
  return out;
}

describe("inline preview", () => {
  const doc = "# Title\n\nsome **bold** and *em* ~~s~~ ==m== `c`\n\nlast";

  it("hides markup on other lines, reveals on the cursor line", () => {
    const v = mk(doc, "lf", doc.length); // cursor on "last"
    const r = ranges(v);
    expect(r.filter((x) => x.replace).length).toBe(1 + 2 + 2 + 2 + 2 + 2);
    expect(r.some((x) => x.cls === "y-h1" && x.from === 0)).toBe(true);
    expect(r.some((x) => x.cls === "y-strong")).toBe(true);
    // header mark and following space hidden
    expect(r.find((x) => x.replace && x.from === 0)?.to).toBe(2);

    v.dispatch({ selection: EditorSelection.cursor(15) }); // inside the formatted line
    const r2 = ranges(v);
    expect(r2.filter((x) => x.replace).length).toBe(1 + 0);
    expect(r2.some((x) => x.cls === "y-strong")).toBe(true);

    v.dispatch({ selection: EditorSelection.cursor(3) }); // heading line
    expect(ranges(v).filter((x) => x.replace && x.from === 0)).toHaveLength(0);
  });

  it("applies decorations in the live view and keeps atomic ranges", () => {
    const v = mk(doc, "lf", doc.length);
    expect(v.dom.querySelector(".y-strong")).not.toBeNull();
    expect(v.dom.querySelector(".cm-line.y-h1")).not.toBeNull();
    expect(v.dom.querySelector(".y-mark")).not.toBeNull();
  });

  it("never changes the document text", () => {
    const corpus: Array<[string, string, Eol]> = [
      ["lf", doc + "\n", "lf"],
      ["crlf", doc.replace(/\n/g, "\r\n"), "crlf"],
      ["cr", doc.replace(/\n/g, "\r"), "cr"],
      ["mixed", "# a\nb **c**\r\nd *e*\rf ==g==\n", "mixed"],
      ["no_final_newline", "a **b**", "lf"],
      ["empty", "", "lf"],
      ["only_nl", "\n", "lf"],
      ["non_ascii", "Grüße **✓** 日本 `x`\n", "lf"],
      ["trailing_ws", "a **b**  \nb\t\n \t \n", "lf"],
      ["cr_cr_lf", "a\r\r\n**b**\n", "lf"],
      ["unclosed", "**a ==b ~~c `d\n# \n#\n", "lf"],
    ];
    for (const [name, text, eol] of corpus) {
      for (const pos of [0, Math.floor(text.length / 2), text.length]) {
        const v = mk(text, eol, Math.min(pos, text.length));
        buildDecorations(v.state, [{ from: 0, to: v.state.doc.length }]);
        expect(v.state.sliceDoc(), name).toBe(text);
      }
    }
  });

  it("arrow keys progress across hidden markup", () => {
    const text = "# T\n**a**\n*b* ==c==\n`d`\nend";
    const v = mk(text, "lf", 0);
    const seen = [v.state.selection.main.head];
    for (let i = 0; i < text.length + 5; i++) {
      cursorCharRight(v);
      const h = v.state.selection.main.head;
      if (h === seen[seen.length - 1]) break;
      expect(h).toBeGreaterThan(seen[seen.length - 1]);
      seen.push(h);
    }
    expect(seen[seen.length - 1]).toBe(text.length);
    for (let i = 0; i < text.length + 5; i++) {
      const before = v.state.selection.main.head;
      cursorCharLeft(v);
      const h = v.state.selection.main.head;
      if (h === before) break;
      expect(h).toBeLessThan(before);
    }
    expect(v.state.selection.main.head).toBe(0);
  });
});

describe("registry seams", () => {
  it("a syntax decorates StrongEmphasis through the engine", () => {
    syntaxes.register("test-strong", {
      id: "test-strong",
      nodes: ["StrongEmphasis"],
      decorate: (n) => [Decoration.mark({ class: "y-test-strong" }).range(n.from, n.to)],
    });
    try {
      const v = mk("a **b** c\n\nend", "lf", 13);
      expect(ranges(v).some((x) => x.cls === "y-test-strong" && x.from === 2 && x.to === 7)).toBe(true);
    } finally {
      syntaxes.unregister("test-strong");
    }
    const v = mk("a **b** c", "lf", 0);
    expect(ranges(v).some((x) => x.cls === "y-test-strong")).toBe(false);
  });

  it("a hover renders for its node via the hover extension helper", () => {
    hovers.register("test-hover", {
      id: "test-hover",
      nodes: ["StrongEmphasis"],
      render: (n) => {
        const el = document.createElement("div");
        el.textContent = `strong ${n.from}-${n.to}`;
        return el;
      },
    });
    try {
      const v = mk("a **b** c", "lf", 0);
      const h = hoverAt(v, 4);
      expect(h?.dom.textContent).toBe("strong 2-7");
      expect(hoverAt(v, 0)).toBeNull();
    } finally {
      hovers.unregister("test-hover");
    }
  });
});

describe("visible ranges and lifecycle", () => {
  it("a node spanning several visible ranges (folded region) is decorated once", () => {
    const doc = "> aa\n> bb\n> cc\n> dd\n\nend";
    const v = mk(doc, "lf", doc.length);
    const whole = ranges(v).filter((x) => x.cls === "y-quote").map((x) => x.from);
    expect(whole).toEqual([0, 5, 10, 15]);
    // Lines 2-3 folded away: two visible ranges, both inside the one Blockquote.
    const b = buildDecorations(v.state, [
      { from: 0, to: 4 },
      { from: 15, to: 19 },
    ]);
    const quote: number[] = [];
    for (const it = b.decorations.iter(); it.value; it.next()) if (it.value.spec.class === "y-quote") quote.push(it.from);
    expect(quote).toEqual([0, 5, 10, 15]);
  });

  it("children in a later range are still decorated when the parent was seen earlier", () => {
    const doc = "> **a**\n> x\n> **b**\n\nend";
    const v = mk(doc, "lf", doc.length);
    const b = buildDecorations(v.state, [
      { from: 0, to: 7 },
      { from: 12, to: 19 },
    ]);
    const strong: number[] = [];
    for (const it = b.decorations.iter(); it.value; it.next()) if (it.value.spec.class === "y-strong") strong.push(it.from);
    expect(strong).toEqual([2, 14]);
  });

  it("compositionend re-render is skipped once the view is destroyed", () => {
    vi.useFakeTimers();
    try {
      const alive = mk("a **b** c");
      const spyAlive = vi.spyOn(alive, "dispatch");
      alive.contentDOM.dispatchEvent(new Event("compositionend"));
      vi.runAllTimers();
      expect(spyAlive).toHaveBeenCalledTimes(1);

      const gone = mk("a **b** c");
      const spyGone = vi.spyOn(gone, "dispatch");
      gone.contentDOM.dispatchEvent(new Event("compositionend"));
      gone.destroy();
      vi.runAllTimers();
      expect(spyGone).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("registering the built-in features is idempotent", () => {
    livePreview();
    const n = syntaxes.all().length;
    expect(() => livePreview()).not.toThrow();
    expect(syntaxes.all().length).toBe(n);
    expect(blocks.all().map((b) => b.node).sort()).toEqual(["BlockMath", "Frontmatter", "HTMLBlock", "Paragraph"]);
  });
});
