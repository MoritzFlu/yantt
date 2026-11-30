// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { undo } from "@codemirror/commands";
import { ensureSyntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { buildDecorations } from "../src/editor/preview/engine";
import { hoverAt } from "../src/editor/preview/hover";
import { internalNoteTarget, setNoteOpener, linkAt } from "../src/editor/preview/syntax/links";
import { absoluteImagePath, parseImgTag, resolveImagePath } from "../src/editor/preview/syntax/images";
import { toggleTask } from "../src/editor/preview/syntax/structure";
import { wrapColour, wrapSelection } from "../src/commands/format";
import type { DocMeta, Eol } from "../src/gen";

const meta = (eol: Eol): DocMeta => ({ eol, bom: false }) as unknown as DocMeta;
const views: EditorView[] = [];
function mk(text: string, sel?: number, path = "notes/a.md"): EditorView {
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta("lf"), () => {}, path);
  views.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  v.dispatch({ selection: EditorSelection.cursor(Math.min(sel ?? Infinity, v.state.doc.length)) });
  return v;
}
afterEach(() => {
  while (views.length) views.pop()!.destroy();
});

interface R {
  from: number;
  to: number;
  cls: string;
  replace: boolean;
  widget: boolean;
}
function ranges(v: EditorView): R[] {
  const b = buildDecorations(v.state, [{ from: 0, to: v.state.doc.length }]);
  const out: R[] = [];
  for (const it = b.decorations.iter(); it.value; it.next()) {
    out.push({ from: it.from, to: it.to, cls: (it.value.spec.class as string) ?? "", replace: !!it.value.point && it.to > it.from, widget: !!it.value.spec.widget });
  }
  return out;
}

describe("lists, tasks, quotes, rules", () => {
  const doc = "- a\n* [ ] t\n+ [x] d\n1. one\n\n> q\n> r\n\n---\n\nend";

  it("bullets become widgets, ordered marks are styled, only off the cursor line", () => {
    const v = mk(doc, doc.length);
    const r = ranges(v);
    expect(r.filter((x) => x.widget && x.to - x.from === 1).map((x) => x.from)).toEqual([0, 4, 12]);
    expect(r.some((x) => x.cls === "y-list-num" && x.from === 20 && x.to === 22)).toBe(true);
    v.dispatch({ selection: EditorSelection.cursor(1) });
    expect(ranges(v).some((x) => x.from === 0 && x.widget)).toBe(false);
  });

  it("task markers become checkbox widgets; checked items get y-task-done", () => {
    const v = mk(doc, doc.length);
    const r = ranges(v);
    expect(r.filter((x) => x.widget && x.to - x.from === 3).map((x) => x.from)).toEqual([6, 14]);
    expect(r.some((x) => x.cls === "y-task-done" && x.from === 17 && x.to === 19)).toBe(true);
    expect(v.dom.querySelectorAll('.y-task[role="checkbox"]')).toHaveLength(2);
    expect(v.dom.querySelector('.y-task[aria-checked="true"]')).not.toBeNull();
    expect(v.dom.querySelector("input")).toBeNull();
  });

  it("checkbox toggle changes exactly one character and undo restores it", () => {
    const v = mk(doc, doc.length);
    const box = v.dom.querySelector<HTMLElement>('.y-task[aria-checked="false"]')!;
    const ev = new MouseEvent("mousedown", { bubbles: true, cancelable: true, button: 0 });
    box.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    const after = v.state.sliceDoc();
    expect(after.length).toBe(doc.length);
    expect(after).toBe(doc.slice(0, 7) + "x" + doc.slice(8));
    undo(v);
    expect(v.state.sliceDoc()).toBe(doc);
    expect(toggleTask(v, 14)).toBe(true);
    expect(v.state.sliceDoc(15, 16)).toBe(" ");
    expect(toggleTask(v, 0)).toBe(false);
  });

  it("blockquote marks hidden unless revealed, lines get the bar", () => {
    const v = mk(doc, doc.length);
    const r = ranges(v);
    expect(r.filter((x) => x.cls === "y-quote").map((x) => x.from)).toEqual([28, 32]);
    expect(r.filter((x) => x.replace && !x.widget).map((x) => [x.from, x.to])).toEqual([[28, 30], [32, 34]]);
    v.dispatch({ selection: EditorSelection.cursor(30) });
    expect(ranges(v).some((x) => x.replace && x.from === 28)).toBe(false);
    expect(ranges(v).some((x) => x.replace && x.from === 32)).toBe(true);
  });

  it("horizontal rule is styled unless revealed", () => {
    const v = mk(doc, doc.length);
    expect(ranges(v).some((x) => x.cls === "y-hr" && x.from === 37)).toBe(true);
    v.dispatch({ selection: EditorSelection.cursor(38) });
    expect(ranges(v).some((x) => x.cls === "y-hr")).toBe(false);
  });
});

describe("links", () => {
  const doc = "[txt](http://x.y \"t\") and <http://a.b> and http://bare.com\n\nend";

  it("hides brackets and destination unless revealed", () => {
    const v = mk(doc, doc.length);
    const r = ranges(v);
    expect(r.filter((x) => x.replace).map((x) => [x.from, x.to])).toEqual([[0, 1], [4, 21], [26, 27], [37, 38]]);
    expect(r.filter((x) => x.cls === "y-link").map((x) => [x.from, x.to])).toEqual([[1, 4], [27, 37], [43, 58]]);
    v.dispatch({ selection: EditorSelection.cursor(2) });
    const r2 = ranges(v);
    expect(r2.filter((x) => x.replace)).toHaveLength(0);
    expect(r2.some((x) => x.cls === "y-link" && x.from === 1)).toBe(true);
  });

  it("hover shows the url and a hint", () => {
    const v = mk(doc, doc.length);
    const h = hoverAt(v, 2);
    expect(h?.dom.textContent).toContain("http://x.y");
    expect(h?.dom.textContent).toContain("Ctrl+click");
    expect(linkAt(v, 2)).toBe("http://x.y");
  });

  it("ctrl+click on an internal link opens the note, external links do nothing", () => {
    const opened: string[] = [];
    const restore = setNoteOpener((p) => opened.push(p));
    try {
      const v = mk("[n](../b/c.md#x) [e](https://e.org)\n\nend", 40);
      const click = (pos: number) => {
        (v as unknown as { posAtCoords: () => number }).posAtCoords = () => pos;
        v.contentDOM.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, ctrlKey: true, button: 0 }));
      };
      click(1);
      click(22);
      expect(opened).toEqual(["b/c.md"]);
    } finally {
      restore();
    }
  });

  it("internalNoteTarget resolves relative to the note directory", () => {
    expect(internalNoteTarget("c.md", "notes")).toBe("notes/c.md");
    expect(internalNoteTarget("../x/y.md#h", "notes/deep")).toBe("notes/x/y.md");
    expect(internalNoteTarget("../../x.md", "notes")).toBeNull();
    expect(internalNoteTarget("https://a/b.md", "")).toBeNull();
    expect(internalNoteTarget("#top", "")).toBeNull();
    expect(internalNoteTarget("img.png", "")).toBeNull();
    expect(internalNoteTarget("/abs.md", "")).toBeNull();
  });
});

describe("images", () => {
  it("parseImgTag is strict", () => {
    expect(parseImgTag('<img src="a.png" width="50" align="left">')).toEqual({ src: "a.png", alt: "", width: "50", align: "left" });
    expect(parseImgTag('<img src="a.png" alt="x y"/>')?.alt).toBe("x y");
    expect(parseImgTag('<img src="a.png" onerror="x">')).toBeNull();
    expect(parseImgTag('<img src="a.png" align="top">')).toBeNull();
    expect(parseImgTag('<img src="a.png" width="5em">')).toBeNull();
    expect(parseImgTag('<img width="5">')).toBeNull();
    expect(parseImgTag('<img src="a.png" src="b.png">')).toBeNull();
    expect(parseImgTag('<img src="a.png"> tail')).toBeNull();
  });

  it("resolves src against the note directory and the vault", () => {
    expect(resolveImagePath("assets/p.png", "notes")).toBe("notes/assets/p.png");
    expect(resolveImagePath("./p.png", "")).toBe("p.png");
    expect(resolveImagePath("../a/p%20q.png", "notes")).toBe("a/p q.png");
    expect(resolveImagePath("../../p.png", "notes")).toBeNull();
    expect(resolveImagePath("http://x/p.png", "")).toBeNull();
    expect(resolveImagePath("/etc/p.png", "")).toBeNull();
    expect(absoluteImagePath("/v/", "notes/p.png")).toBe("/v/notes/p.png");
  });

  it("markdown and html images replace their markup unless revealed", () => {
    const doc = '![alt](a/b.png) x\n\n<img src="c.png" width="40" align="right">\n\nend';
    const v = mk(doc, doc.length);
    const r = ranges(v).filter((x) => x.widget);
    expect(r.map((x) => [x.from, x.to])).toEqual([[0, 15]]); // the standalone HTML img is a block widget (block.ts)
    expect(v.dom.querySelectorAll(".y-img")).toHaveLength(2);
    expect(v.dom.querySelector(".y-img-right")).not.toBeNull();
    expect(v.dom.querySelector(".y-img-missing")?.textContent).toBe("alt");
    v.dispatch({ selection: EditorSelection.cursor(3) });
    const r2 = ranges(v).filter((x) => x.widget);
    expect(r2[0]).toMatchObject({ from: 15, to: 15, replace: false });
  });
});

describe("colour spans", () => {
  const sp = (c: string, t: string) => `<span style="color:${c}">${t}</span>`;
  const spans = (v: EditorView) => ranges(v).filter((x) => /^y-text-/.test(x.cls));

  it("decorates a valid pair and hides the tags unless revealed", () => {
    const doc = `a ${sp("red", "hi **b**")} z\n\nend`;
    const v = mk(doc, doc.length);
    expect(spans(v).map((x) => [x.cls, x.from, x.to])).toEqual([["y-text-red", 26, 34]]);
    expect(ranges(v).filter((x) => x.replace && !x.widget).map((x) => [x.from, x.to])).toEqual(expect.arrayContaining([[2, 26], [34, 41]]));
    v.dispatch({ selection: EditorSelection.cursor(5) });
    expect(ranges(v).filter((x) => x.replace && x.from === 2)).toHaveLength(0);
    expect(spans(v)).toHaveLength(1);
  });

  it("leaves unclosed, nested, unknown and cross-block spans raw", () => {
    const cases = [
      `<span style="color:red">open only\n\nend`,
      `only close</span>\n\nend`,
      `<span style="color:pink">x</span>\n\nend`,
      `<span style="color:red">a <span style="color:blue">b</span> c</span>\n\nend`,
      `<span style="color:red">a\n\nb</span>\n\nend`,
      `<span style="color:#f00">a</span>\n\nend`,
      `<span style="color:red;background:blue">a</span>\n\nend`,
    ];
    for (const doc of cases) {
      const v = mk(doc, doc.length);
      const r = ranges(v);
      // the nested case pairs the inner span only
      const hidden = r.filter((x) => x.replace && !x.widget);
      if (doc.includes("color:blue")) {
        expect(spans(v).map((x) => x.cls)).toEqual(["y-text-blue"]);
        expect(hidden).toHaveLength(2);
      } else {
        expect(spans(v), doc).toHaveLength(0);
        expect(hidden, doc).toHaveLength(0);
      }
      expect(v.state.sliceDoc()).toBe(doc);
    }
  });

  it("commands wrap the selection or insert an empty pair", () => {
    const v = mk("hello world", 0);
    v.dispatch({ selection: EditorSelection.range(0, 5) });
    wrapColour(v, "green");
    expect(v.state.sliceDoc()).toBe(`${sp("green", "hello")} world`);
    expect(v.state.sliceDoc(v.state.selection.main.from, v.state.selection.main.to)).toBe("hello");
    const w = mk("a  b", 2);
    wrapColour(w, "blue");
    expect(w.state.sliceDoc()).toBe(`a ${sp("blue", "")} b`);
    expect(w.state.selection.main.head).toBe(2 + '<span style="color:blue">'.length);
    const h = mk("x y", 0);
    h.dispatch({ selection: EditorSelection.range(2, 3) });
    wrapSelection(h, "==", "==");
    expect(h.state.sliceDoc()).toBe("x ==y==");
  });
});

describe("document text is never changed by rendering", () => {
  it("corpus with all new syntaxes", () => {
    const base =
      "- a\n* [ ] t\n+ [x] d\n1. one\n> q\n> r\n---\n[l](u.md) <http://a.b> http://c.d ![i](p.png) <img src=\"q.png\" width=\"3\">\n" +
      '<span style="color:red">r</span> <span style="color:x">u</span> </span> <span style="color:blue">\n\n<img src="z.png" align="left">\n';
    const corpus = [base, base.replace(/\n/g, "\r\n"), base.replace(/\n/g, "\r"), base.slice(0, -1), "", "- [ ]", "> ", "![](", "[", "<span style=\"color:red\">"];
    for (const text of corpus) {
      for (const pos of [0, Math.floor(text.length / 2), text.length]) {
        const v = mk(text, pos);
        ranges(v);
        expect(v.state.sliceDoc()).toBe(text);
        expect(() => v.dom.querySelectorAll(".y-img")).not.toThrow();
      }
    }
  });
});
