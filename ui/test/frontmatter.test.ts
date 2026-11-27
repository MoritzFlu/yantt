// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { buildDecorations } from "../src/editor/preview/engine";
import { blockDecorations } from "../src/editor/preview/block";
import { frontmatterEnd } from "../src/editor/preview/parser/frontmatter";
import { parseFrontmatter } from "../src/editor/preview/syntax/frontmatter";
import type { DocMeta } from "../src/gen";

const meta = { eol: "lf", bom: false } as unknown as DocMeta;
const views: EditorView[] = [];
afterEach(() => {
  for (const v of views.splice(0)) v.destroy();
  document.body.innerHTML = "";
});

function mk(text: string, sel: number): EditorView {
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta, () => {});
  views.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  v.dispatch({ selection: EditorSelection.cursor(Math.min(sel, v.state.doc.length)) });
  return v;
}

const DOC = "---\ntype: idea\ntopics: [rust, web]\ncreated: 2026-11-27\n---\n# Title\n\nbody\n";

function names(v: EditorView): string[] {
  const out: string[] = [];
  syntaxTree(v.state).iterate({ enter: (n) => void out.push(n.name) });
  return out;
}

function widgets(v: EditorView): HTMLElement[] {
  const out: HTMLElement[] = [];
  for (const it = blockDecorations(v.state).iter(); it.value; it.next()) {
    const w = it.value.spec.widget as { toDOM(v: EditorView): HTMLElement } | undefined;
    if (w) out.push(w.toDOM(v));
  }
  return out;
}

describe("frontmatter in the editor", () => {
  it("is one Frontmatter node: no setext heading, rule, or link inside; document text unchanged", () => {
    const v = mk("---\ntitle: [x](y)\ntype: a\n---\n# H\n", 1000);
    const n = names(v);
    expect(n).toContain("Frontmatter");
    expect(n).not.toContain("SetextHeading2");
    expect(n).not.toContain("HorizontalRule");
    expect(n).not.toContain("Link");
    expect(n).toContain("ATXHeading1");
    expect(v.state.doc.toString()).toBe("---\ntitle: [x](y)\ntype: a\n---\n# H\n");
  });

  it("a lone --- or an unclosed block is not frontmatter; a later --- is a rule", () => {
    expect(names(mk("---\nno end\n", 0))).not.toContain("Frontmatter");
    expect(names(mk("text\n---\na: b\n---\n", 0))).not.toContain("Frontmatter");
    expect(frontmatterEnd("---\na: 1\n...\nx")).toBe(12);
    expect(frontmatterEnd("---\r\na: 1\r\n---\r\nx")).toBe(15);
    expect(frontmatterEnd("--- x\na: 1\n---\n")).toBe(-1);
  });

  it("the 64 KiB cap counts UTF-8 bytes like the index", () => {
    const close = "---\n";
    // "é" is 2 bytes: 16 Ki chars = 32 KiB, 32 Ki chars = 64 KiB.
    const fits = (n: number) => `---\n${"é".repeat(n)}\n${close}`;
    const total = (n: number) => new TextEncoder().encode(fits(n)).length - 1; // block without the final newline
    const ok = 32 * 1024 - 4; // 4 + 2*ok + 1 + 3 = 64 KiB
    expect(total(ok)).toBe(64 * 1024);
    expect(frontmatterEnd(fits(ok))).toBeGreaterThan(0);
    expect(frontmatterEnd(fits(ok + 1))).toBe(-1);
    // as characters the longer block is far below the cap
    expect(fits(ok + 1).length).toBeLessThan(64 * 1024);
    expect(frontmatterEnd("---\n" + "a".repeat(60 * 1024) + "\n---\n")).toBeGreaterThan(0);
  });

  it("shows dim chips for type, topics and created when the caret is elsewhere", () => {
    const v = mk(DOC, DOC.length);
    const w = widgets(v);
    expect(w).toHaveLength(1);
    const chips = [...w[0]!.querySelectorAll<HTMLElement>(".y-fm-chip")].map((c) => `${c.dataset.key}:${c.textContent}`);
    expect(chips).toEqual(["type:idea", "topics:rust", "topics:web", "created:2026-11-27"]);
  });

  it("reveals the raw block (dim monospace lines, no widget) when the caret is inside", () => {
    const v = mk(DOC, 8);
    expect(widgets(v)).toHaveLength(0);
    const b = buildDecorations(v.state, [{ from: 0, to: v.state.doc.length }]);
    let lines = 0;
    for (const it = b.decorations.iter(); it.value; it.next()) if (it.value.spec.class === "y-frontmatter-src") lines++;
    expect(lines).toBe(5);
    v.dispatch({ selection: EditorSelection.cursor(DOC.length) });
    expect(widgets(v)).toHaveLength(1);
  });

  it("a bare caret at offset 0 (where a note opens) still shows the chips; a click on them reveals", () => {
    const v = mk(DOC, 0);
    expect(widgets(v)).toHaveLength(1);
    widgets(v)[0]!.dispatchEvent(new Event("mousedown", { cancelable: true }));
    expect(widgets(v)).toHaveLength(0);
  });

  it("complex YAML shows the raw block dimmed instead of chips", () => {
    const text = "---\nmeta:\n  nested: 1\n---\nx\n";
    expect(parseFrontmatter(text.slice(0, text.indexOf("x")).trimEnd())).toBeNull();
    const v = mk(text, text.length);
    const w = widgets(v);
    expect(w[0]!.classList.contains("y-frontmatter-raw")).toBe(true);
    expect(w[0]!.textContent).toBe("---\nmeta:\n  nested: 1\n---");
  });
});

describe("parseFrontmatter", () => {
  it("reads scalars, flow lists, block lists, quotes and comments", () => {
    const m = parseFrontmatter('---\ntype: "idea" # c\ntopics:\n  - a\n  - b c\ncreated: 2026-01-02\nempty:\n---')!;
    expect(m.get("type")).toBe("idea");
    expect(m.get("topics")).toEqual(["a", "b c"]);
    expect(m.get("created")).toBe("2026-01-02");
    expect(m.get("empty")).toEqual([]);
  });
  it("gives up on block scalars, anchors and multi-line values", () => {
    expect(parseFrontmatter("---\na: |\n---")).toBeNull();
    expect(parseFrontmatter("---\na: &x 1\n---")).toBeNull();
    expect(parseFrontmatter("---\na: b\n  continued\n---")).toBeNull();
  });
});
