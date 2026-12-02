// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { CompletionContext } from "@codemirror/autocomplete";
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { buildDecorations } from "../src/editor/preview/engine";
import { hoverAt } from "../src/editor/preview/hover";
import { openWikiLinkAt, wikiCompletions } from "../src/editor/preview/syntax/wikilinks";
import { parseWikiInner } from "../src/editor/preview/parser/wikilink";
import { findHeading, jumpTo, openNoteAt, setNoteOpenImpl } from "../src/editor/navigate";
import { livePreview } from "../src/editor/preview";
import { resetNotesCache, listNotes, resolveWikiTarget } from "../src/notes/cache";
import { setInvoke } from "../src/ipc";
import type { DocMeta, NoteSummary } from "../src/gen";

const meta = { eol: "lf", bom: false } as unknown as DocMeta;
const N = (path: string, title: string): NoteSummary => ({ path, title, type: null, topics: [], mtime: 0, hash: "h", createdEstimated: false });
const NOTES = [N("projects/tsn-sync.md", "TSN Sync"), N("ebpf.md", "eBPF")];
const views: EditorView[] = [];
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function mk(text: string, sel?: number): EditorView {
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta, () => {});
  views.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  v.dispatch({ selection: EditorSelection.cursor(Math.min(sel ?? Infinity, v.state.doc.length)) });
  return v;
}

function ranges(v: EditorView) {
  const b = buildDecorations(v.state, [{ from: 0, to: v.state.doc.length }]);
  const out: { from: number; to: number; cls: string; replace: boolean }[] = [];
  for (const it = b.decorations.iter(); it.value; it.next()) out.push({ from: it.from, to: it.to, cls: (it.value.spec.class as string) ?? "", replace: !!it.value.point && it.to > it.from });
  return out;
}

function nodes(v: EditorView, name: string): string[] {
  const out: string[] = [];
  syntaxTree(v.state).iterate({ enter: (n) => void (n.name === name && out.push(v.state.sliceDoc(n.from, n.to))) });
  return out;
}

// jsdom lacks layout; CodeMirror's measure pass (after a scroll effect) needs these.
const rangeProto = Range.prototype as unknown as Record<string, unknown>;
rangeProto.getClientRects ??= () => [];
rangeProto.getBoundingClientRect ??= () => ({ left: 0, right: 0, top: 0, bottom: 0, width: 0, height: 0 });

beforeEach(async () => {
  resetNotesCache();
  setInvoke(async () => ({ type: "notes", data: { notes: NOTES, indexing: false } }));
  await listNotes();
});
afterEach(() => {
  while (views.length) views.pop()!.destroy();
  document.body.textContent = "";
});

describe("wiki-link syntax", () => {
  it("parses target, heading, alias like the index", () => {
    expect(parseWikiInner("Note")).toEqual({ target: "Note", heading: null, alias: null });
    expect(parseWikiInner("Note#Head|Al")).toEqual({ target: "Note", heading: "Head", alias: "Al" });
    expect(parseWikiInner(" spaced | x ")).toEqual({ target: "spaced", heading: null, alias: "x" });
    expect(parseWikiInner("#self")).toEqual({ target: "", heading: "self", alias: null });
  });

  it("builds WikiLink nodes; rejects unclosed, multi-line, nested and code", () => {
    const v = mk("[[a]] [[b#h|c]] [[unclosed\n\n[[x\ny]] `[[code]]` [[a[b]]");
    expect(nodes(v, "WikiLink")).toEqual(["[[a]]", "[[b#h|c]]"]);
    expect(nodes(v, "WikiLinkAlias")).toEqual(["c"]);
    expect(nodes(v, "WikiLinkTarget")).toEqual(["a", "b#h"]);
  });

  it("is not applied inside frontmatter", () => {
    const v = mk("---\nrelated: [[fm]]\n---\n\ntext [[ebpf]]", 100);
    const r = ranges(v);
    expect(r.filter((x) => x.cls.includes("y-wikilink")).length).toBe(1);
  });
});

describe("wiki-link preview", () => {
  it("shows the alias as a pill and hides the brackets away from the cursor", () => {
    const text = "see [[ebpf#Intro|the eBPF note]] now\n\nlast";
    const v = mk(text, text.length);
    const r = ranges(v);
    const pill = r.find((x) => x.cls === "y-wikilink")!;
    expect(v.state.sliceDoc(pill.from, pill.to)).toBe("the eBPF note");
    const hidden = r.filter((x) => x.replace).map((x) => v.state.sliceDoc(x.from, x.to));
    expect(hidden).toEqual(["[[", "ebpf#Intro|", "]]"]);
  });

  it("shows the target when there is no alias; reveals the source on the cursor line (D9)", () => {
    const text = "see [[ebpf]]";
    const v = mk(text, 0);
    expect(ranges(v).filter((x) => x.replace)).toHaveLength(0);
    v.dispatch({ selection: EditorSelection.cursor(0) });
    const v2 = mk(text + "\n\nlast", text.length + 4);
    const r = ranges(v2);
    expect(v2.state.sliceDoc(r.find((x) => x.cls === "y-wikilink")!.from, r.find((x) => x.cls === "y-wikilink")!.to)).toBe("ebpf");
    expect(r.filter((x) => x.replace)).toHaveLength(2);
  });

  it("marks unresolved targets (D19 resolution, case-insensitive stem or title)", () => {
    const text = "[[EBPF]] [[TSN Sync]] [[missing]] [[projects/tsn-sync]]\n\nx";
    const v = mk(text, text.length);
    const cls = ranges(v).filter((x) => x.cls.startsWith("y-wikilink")).map((x) => `${v.state.sliceDoc(x.from, x.to)}:${x.cls.includes("unresolved") ? "dim" : "ok"}`);
    expect(cls).toEqual(["EBPF:ok", "TSN Sync:ok", "missing:dim", "projects/tsn-sync:ok"]);
  });

  it("hover shows title and path of the target, or that it is missing", () => {
    const text = "[[ebpf]] [[nope]]";
    const v = mk(text, 0);
    expect(hoverAt(v, 3)!.dom.textContent).toContain("eBPF — ebpf.md");
    expect(hoverAt(v, 12)!.dom.textContent).toContain("No note named");
  });

  it("is part of the preview extension set", () => {
    expect(livePreview()).toBeTruthy();
  });
});

describe("opening wiki-links", () => {
  it("Ctrl+click path opens the resolved note and jumps to the heading", async () => {
    const opener = vi.fn();
    const off = setNoteOpenImpl(opener);
    const v = mk("go [[tsn sync#Agenda]] and [[nope]]");
    expect(await openWikiLinkAt(v, 5)).toBe(true);
    expect(opener).toHaveBeenCalledWith("projects/tsn-sync.md");
    expect(await openWikiLinkAt(v, 0)).toBe(false);
    off();
  });

  it("unresolved links toast instead of opening", async () => {
    const opener = vi.fn();
    const off = setNoteOpenImpl(opener);
    const v = mk("[[nope]]");
    await openWikiLinkAt(v, 3);
    expect(opener).not.toHaveBeenCalled();
    expect([...document.querySelectorAll(".y-toast")].map((t) => t.textContent)).toContain("No note named “nope”");
    off();
  });

  it("[[#heading]] jumps inside the note", async () => {
    const v = mk("[[#Two]]\n\n# One\n\n# Two\n\ntext", 20);
    await openWikiLinkAt(v, 3);
    expect(v.state.doc.lineAt(v.state.selection.main.head).text).toBe("# Two");
  });
});

describe("navigate", () => {
  it("finds headings by text or slug and jumps to lines", () => {
    const v = mk("# One\n\n## Two Words\n\ntext\n");
    expect(findHeading(v, "two words")).toBe(7);
    expect(findHeading(v, "two-words")).toBe(7);
    expect(findHeading(v, "zzz")).toBeNull();
    expect(jumpTo(v, { line: 5 })).toBe(true);
    expect(v.state.doc.lineAt(v.state.selection.main.head).number).toBe(5);
    expect(jumpTo(v, { heading: "missing" })).toBe(false);
  });

  it("openNoteAt opens, then jumps once the editor exists", async () => {
    const v = mk("# A\n\n# Target\n");
    const { setActiveController, registerController, unregisterController } = await import("../src/editor/controllers");
    const fake = { path: "x.md", docId: 99, view: v } as never;
    const opener = vi.fn();
    const off = setNoteOpenImpl(opener);
    openNoteAt("x.md", { heading: "Target" });
    await sleep(20);
    expect(v.state.selection.main.head).not.toBe(5);
    registerController(fake);
    await sleep(150);
    expect(v.state.doc.lineAt(v.state.selection.main.head).text).toBe("# Target");
    unregisterController(fake);
    setActiveController(null);
    off();
  });
});

describe("[[ completion", () => {
  const ctx = (v: EditorView) => new CompletionContext(v.state, v.state.selection.main.head, true);

  it("asks the core and inserts stem]]", async () => {
    const calls: unknown[] = [];
    setInvoke(async (_c, a) => {
      calls.push(a!.cmd);
      return { type: "candidates", data: { items: [{ stem: "tsn-sync", title: "TSN Sync", path: "projects/tsn-sync.md" }], indexing: false } };
    });
    const v = mk("see [[ts");
    const res = (await wikiCompletions(ctx(v)))!;
    expect(calls).toEqual([{ type: "complete", data: { kind: "wikiLink", prefix: "ts" } }]);
    expect(res.from).toBe(6);
    const o = res.options[0]!;
    expect(o.label).toBe("tsn-sync");
    (o.apply as (v: EditorView, c: unknown, f: number, t: number) => void)(v, o, res.from, v.state.selection.main.head);
    expect(v.state.doc.toString()).toBe("see [[tsn-sync]]");
    expect(v.state.selection.main.head).toBe(16);
  });

  it("does not offer outside [[ and stays quiet while indexing", async () => {
    setInvoke(async () => ({ type: "candidates", data: { items: [], indexing: true } }));
    expect(await wikiCompletions(ctx(mk("plain text")))).toBeNull();
    expect(await wikiCompletions(ctx(mk("a [[b")))).toBeNull();
  });

  it("inserts the shortest unique path suffix when the stem is ambiguous", async () => {
    resetNotesCache();
    const notes = [N("projects/todo.md", "Todo"), N("home/todo.md", "Todo"), N("a/b/Todo.md", "Todo"), N("ebpf.md", "eBPF")];
    setInvoke(async (_c, a) => {
      const cmd = a!.cmd as { type: string };
      if (cmd.type === "listNotes") return { type: "notes", data: { notes, indexing: false } };
      return { type: "candidates", data: { items: notes.slice(0, 2).concat(notes[3]!).map((n) => ({ stem: n.path.replace(/^.*\//, "").replace(/\.md$/, ""), title: n.title, path: n.path })), indexing: false } };
    });
    const v = mk("see [[to");
    const res = (await wikiCompletions(ctx(v)))!;
    const apply = (i: number) => {
      const w = mk("see [[to");
      const o = res.options[i]!;
      (o.apply as (v: EditorView, c: unknown, f: number, t: number) => void)(w, o, 6, w.state.selection.main.head);
      return w.state.doc.toString();
    };
    expect(apply(0)).toBe("see [[projects/todo]]");
    expect(apply(1)).toBe("see [[home/todo]]");
    expect(apply(2)).toBe("see [[ebpf]]");
    // the inserted target resolves to the chosen note
    expect(resolveWikiTarget(notes, "projects/todo")).toMatchObject({ note: { path: "projects/todo.md" }, ambiguous: false });
  });

  it("is quiet inside code and frontmatter", async () => {
    setInvoke(async () => ({ type: "candidates", data: { items: [{ stem: "x", title: "x", path: "x.md" }], indexing: false } }));
    expect(await wikiCompletions(ctx(mk("`a [[x`\n\ntext")  ))).toBeNull();
    const inline = "`a [[x`";
    expect(await wikiCompletions(ctx(mk(inline, inline.length - 1)))).toBeNull();
    const fence = "```\n[[x\n```\n";
    expect(await wikiCompletions(ctx(mk(fence, 7)))).toBeNull();
    const code = "    [[x\n";
    expect(await wikiCompletions(ctx(mk(code, 7)))).toBeNull();
    const fm = "---\ntitle: [[x\n---\nbody";
    expect(await wikiCompletions(ctx(mk(fm, 15)))).toBeNull();
    const ok = "text [[x";
    expect(await wikiCompletions(ctx(mk(ok)))).not.toBeNull();
  });

  it("is an additional language-data source, not an override of other sources", () => {
    const v = mk("see [[ts");
    const srcs = v.state.languageDataAt<unknown>("autocomplete", 6);
    expect(srcs).toContain(wikiCompletions);
  });
});
