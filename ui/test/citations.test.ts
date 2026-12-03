// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { CompletionContext, type Completion } from "@codemirror/autocomplete";
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { createEditor } from "../src/editor/editor-view";
import { buildDecorations } from "../src/editor/preview/engine";
import { hoverAt } from "../src/editor/preview/hover";
import { buildCiteCard, citationKeyAt, citeCompletions, showCitationDetails } from "../src/editor/preview/syntax/citations";
import { parseCitations } from "../src/editor/preview/parser/citation";
import { citeInfo, resetCiteCache } from "../src/notes/cite";
import { openCitePicker } from "../src/notes/cite-picker";
import { resetNotesCache } from "../src/notes/cache";
import { setInvoke } from "../src/ipc";
import { setNoteOpenImpl } from "../src/editor/navigate";
import type { CiteItem, Cmd, DocMeta } from "../src/gen";

const meta = { eol: "lf", bom: false } as unknown as DocMeta;
const ITEMS: CiteItem[] = [
  { citekey: "smith2020tsn", title: "Time-Sensitive Networking in Practice", authors: ["Ann Smith", "Bob Jones"], shortAuthors: "Smith & Jones", year: "2020", key: "ABCD1234", hasPdf: true },
  { citekey: "doe1999ebpf", title: "Extended Berkeley Packet Filters", authors: ["J. Doe"], shortAuthors: "Doe", year: "1999", key: null, hasPdf: false },
];
const views: EditorView[] = [];
const calls: Cmd[] = [];
let offline = false;
let bbtMissing = false;

function mk(text: string, sel?: number): EditorView {
  const v = createEditor(document.body.appendChild(document.createElement("div")), text, meta, () => {});
  views.push(v);
  ensureSyntaxTree(v.state, v.state.doc.length, 5000);
  v.dispatch({ selection: EditorSelection.cursor(Math.min(sel ?? Infinity, v.state.doc.length)) });
  return v;
}

function names(v: EditorView, name: string): string[] {
  const out: string[] = [];
  syntaxTree(v.state).iterate({ enter: (n) => void (n.name === name && out.push(v.state.sliceDoc(n.from, n.to))) });
  return out;
}

function ranges(v: EditorView) {
  const b = buildDecorations(v.state, [{ from: 0, to: v.state.doc.length }]);
  const out: { from: number; to: number; cls: string; replace: boolean }[] = [];
  for (const it = b.decorations.iter(); it.value; it.next()) out.push({ from: it.from, to: it.to, cls: (it.value.spec.class as string) ?? "", replace: !!it.value.point && it.to > it.from });
  return out;
}

const rangeProto = Range.prototype as unknown as Record<string, unknown>;
rangeProto.getClientRects ??= () => [];
rangeProto.getBoundingClientRect ??= () => ({ left: 0, right: 0, top: 0, bottom: 0, width: 0, height: 0 });

beforeEach(() => {
  resetCiteCache();
  resetNotesCache();
  calls.length = 0;
  offline = false;
  bbtMissing = false;
  setInvoke(async (_c, args) => {
    const cmd = (args as { cmd: Cmd }).cmd;
    calls.push(cmd);
    switch (cmd.type) {
      case "citeSearch": {
        const q = cmd.data.query.toLowerCase();
        const items = ITEMS.filter((i) => q.split(/\s+/).every((w) => `${i.shortAuthors} ${i.title} ${i.citekey}`.toLowerCase().includes(w)));
        return { type: "citeResults", data: { items, source: offline ? "cache" : "zotero", offline, bbtMissing } };
      }
      case "citeInfo":
        return { type: "citeInfo", data: { item: ITEMS.find((i) => i.citekey === cmd.data.citekey) ?? null, offline, bbtMissing } };
      case "citeOpenPdf":
      case "citeRefreshLibrary":
        return { type: "ok" };
      case "citeLiteratureNote":
        return { type: "literatureNote", data: { path: `lit/${cmd.data.citekey}.md`, created: true } };
      case "listNotes":
        return { type: "notes", data: { notes: [], indexing: false } };
      default:
        throw new Error(`unexpected ${cmd.type}`);
    }
  });
});
afterEach(() => {
  while (views.length) views.pop()!.destroy();
  document.body.textContent = "";
});

describe("citation parser", () => {
  const texts = (s: string) => parseCitations(s).map((m) => s.slice(m.from, m.to));
  const keys = (s: string) => parseCitations(s).flatMap((m) => m.keys.map((k) => k.key));

  it("finds bracketed groups with several keys, locators and prefixes", () => {
    expect(texts("see [@a] and [@b; @c, p. 3] and [see @d, ch. 2; -@e].")).toEqual(["[@a]", "[@b; @c, p. 3]", "[see @d, ch. 2; -@e]"]);
    expect(keys("[@b; @c, p. 3] [see @d; -@e]")).toEqual(["b", "c", "d", "e"]);
  });

  it("finds bare keys in prose, with Pandoc punctuation rules", () => {
    expect(keys("As @smith2020 showed, and @doe:1999a. Also (@x_y-z) and \"@q\".")).toEqual(["smith2020", "doe:1999a", "x_y-z", "q"]);
    expect(keys("@start of line")).toEqual(["start"]);
    expect(keys("@smith2020.")).toEqual(["smith2020"]);
  });

  it("never takes emails, user handles in URLs or lone @", () => {
    expect(keys("mail me@example.org or a.b@c.de, https://x.com/@user, @ alone, @-x, 50@home")).toEqual([]);
    expect(keys("[mail me@example.org]")).toEqual([]);
  });

  it("leaves links, unclosed and multi-line brackets alone", () => {
    // Not groups; the keys inside are bare keys here (the editor skips those inside link text).
    expect(texts("[@a](http://x) [@b][ref] [@c\nd] [@e")).toEqual(["@a", "@b", "@c", "@e"]);
    expect(parseCitations("[@a](http://x)").every((m) => !m.bracket)).toBe(true);
  });
});

describe("citation nodes", () => {
  it("builds Citation nodes with keys; not in code, links or frontmatter", () => {
    const v = mk("[@a; @b] bare @c `@code [@x]` [link @in](http://x) me@x.org\n\n```\n@fence [@y]\n```\n");
    expect(names(v, "Citation")).toEqual(["[@a; @b]", "@c", "@in"]);
    expect(names(v, "CitationKey")).toEqual(["@a", "@b", "@c", "@in"]);
  });

  it("pills skip link text and frontmatter", () => {
    const v = mk("---\ncites: [@fm]\n---\n\n[link @in](http://x) and @ok\n\nlast", 200);
    const r = ranges(v).filter((x) => x.cls.includes("y-cite"));
    expect(r.map((x) => v.state.sliceDoc(x.from, x.to))).toEqual(["@ok"]);
  });
});

describe("citation pills", () => {
  it("hides brackets away from the cursor and reveals them on its line (D9)", () => {
    const text = "see [@smith2020tsn; @doe1999ebpf, p. 3] now\n\nlast";
    const away = mk(text, text.length);
    const r = ranges(away);
    expect(r.filter((x) => x.cls === "y-cite").map((x) => away.state.sliceDoc(x.from, x.to))).toEqual(["@smith2020tsn", "@doe1999ebpf"]);
    expect(r.filter((x) => x.replace).map((x) => away.state.sliceDoc(x.from, x.to))).toEqual(["[", "]"]);
    const on = mk(text, 6);
    expect(ranges(on).filter((x) => x.replace)).toHaveLength(0);
  });

  it("bare keys have no brackets to hide", () => {
    const v = mk("as @smith2020tsn said\n\nlast", 30);
    expect(ranges(v).filter((x) => x.replace)).toHaveLength(0);
    expect(ranges(v).filter((x) => x.cls === "y-cite")).toHaveLength(1);
  });

  it("dims keys Zotero does not know, but not while offline or unasked", async () => {
    const text = "[@smith2020tsn] [@nope] @gone\n\nlast";
    const v = mk(text, text.length);
    const dim = () => ranges(v).filter((x) => x.cls.includes("y-cite-unresolved")).map((x) => v.state.sliceDoc(x.from, x.to));
    expect(dim()).toEqual([]);
    await Promise.all(["smith2020tsn", "nope", "gone"].map(citeInfo));
    expect(dim()).toEqual(["@nope", "@gone"]);
    resetCiteCache();
    offline = true;
    await Promise.all(["nope", "gone"].map(citeInfo));
    expect(dim()).toEqual([]);
  });
});

async function complete(text: string, pos: number) {
  const v = mk(text, pos);
  const res = await citeCompletions(new CompletionContext(v.state, pos, true));
  return { v, res };
}

function applyOption(v: EditorView, res: NonNullable<Awaited<ReturnType<typeof citeCompletions>>>, i: number, to: number): void {
  const o = res.options[i] as Completion;
  (o.apply as (v: EditorView, c: Completion, from: number, to: number) => void)(v, o, res.from, to);
}

describe("@ completion", () => {
  it("lists 'Author Year — Title' with the key as detail", async () => {
    const { res } = await complete("see @tsn", 8);
    expect(res!.options.map((o) => o.detail)).toEqual(["smith2020tsn", "several words"]);
    const all = (await complete("see @", 5)).res!;
    expect(all.options.filter((o) => o.type === "cite").map((o) => [o.label, o.detail])).toEqual([
      ["Smith & Jones 2020 — Time-Sensitive Networking in Practice", "smith2020tsn"],
      ["Doe 1999 — Extended Berkeley Packet Filters", "doe1999ebpf"],
    ]);
  });

  it("filters through the core and inserts [@key] outside brackets", async () => {
    const { v, res } = await complete("see @berk now", 9);
    expect(calls.at(-1)).toEqual({ type: "citeSearch", data: { query: "berk", limit: 30 } });
    expect(res!.from).toBe(4);
    applyOption(v, res!, 0, 9);
    expect(v.state.doc.toString()).toBe("see [@doe1999ebpf] now");
    expect(v.state.selection.main.head).toBe(18);
  });

  it("inserts @key inside brackets", async () => {
    const { v, res } = await complete("see [@smith2020tsn; @doe", 24);
    applyOption(v, res!, 0, 24);
    expect(v.state.doc.toString()).toBe("see [@smith2020tsn; @doe1999ebpf");
    const b = await complete("[see @sm", 8);
    applyOption(b.v, b.res!, 0, 8);
    expect(b.v.state.doc.toString()).toBe("[see @smith2020tsn");
  });

  it("does not trigger on emails, in code, wiki-links, links or frontmatter", async () => {
    for (const [text, pos] of [
      ["mail me@exa", 11],
      ["`code @sm`", 9],
      ["[[wiki @sm", 10],
      ["[l @sm](http://x)", 8],
      ["---\nk: @sm\n---\n\nx", 10],
      ["```\n@sm\n```", 7],
    ] as const) {
      expect((await complete(text, pos)).res, text).toBeNull();
    }
  });

  it("adds an offline row with the source that reconnects when picked", async () => {
    offline = true;
    const { v, res } = await complete("x @doe", 6);
    const row = res!.options.at(-2)!;
    expect(row.type).toBe("cite-footer");
    expect(row.label).toContain("Zotero offline");
    expect(res!.options).toHaveLength(3);
    applyOption(v, res!, 1, 6);
    expect(v.state.doc.toString()).toBe("x @doe");
    expect(calls.at(-1)).toEqual({ type: "citeRefreshLibrary" });
  });

  it("ends with 'Search Zotero…', which opens the search box with the typed text", async () => {
    const { v, res } = await complete("x @doe", 6);
    expect(res!.options.at(-1)!.label).toBe("Search Zotero…");
    applyOption(v, res!, res!.options.length - 1, 6);
    const input = document.querySelector<HTMLInputElement>(".y-qi-input")!;
    expect(input.value).toBe("doe");
  });

  it("returns nothing when online and nothing matches", async () => {
    expect((await complete("x @zzzz", 7)).res).toBeNull();
  });
});

describe("Insert Citation search box", () => {
  async function pick(text: string, pos: number, query: string): Promise<EditorView> {
    const v = mk(text, pos);
    openCitePicker(v, query);
    const input = document.querySelector<HTMLInputElement>(".y-qi-input")!;
    input.dispatchEvent(new Event("input"));
    for (let i = 0; i < 20 && !document.querySelector(".y-qi-row:not(.disabled)"); i++) await new Promise((r) => setTimeout(r, 5));
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    return v;
  }

  it("matches several words in any order and inserts [@key]", async () => {
    const v = await pick("see ", 4, "packet berkeley");
    expect(calls.find((c) => c.type === "citeSearch")).toEqual({ type: "citeSearch", data: { query: "packet berkeley", limit: 50 } });
    expect(v.state.doc.toString()).toBe("see [@doe1999ebpf]");
  });

  it("inserts @key inside brackets", async () => {
    const v = await pick("[see ", 5, "smith networking");
    expect(v.state.doc.toString()).toBe("[see @smith2020tsn");
  });
});

describe("hover card and details command", () => {
  it("hover shows title, authors, year and the actions; per key of a group", async () => {
    const text = "[@smith2020tsn; @doe1999ebpf]";
    const v = mk(text, 0);
    await Promise.all(["smith2020tsn", "doe1999ebpf"].map(citeInfo));
    const h1 = hoverAt(v, 5)!.dom;
    expect(h1.textContent).toContain("Time-Sensitive Networking in Practice");
    expect(h1.textContent).toContain("Ann Smith, Bob Jones · 2020");
    const h2 = hoverAt(v, 22)!.dom;
    expect(h2.textContent).toContain("Extended Berkeley Packet Filters");
    expect([...h2.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Open PDF", "Create literature note"]);
    expect(h2.querySelector<HTMLButtonElement>("button")!.disabled).toBe(true);
  });

  it("card actions dispatch openPdf and the literature note, then open it", async () => {
    await citeInfo("smith2020tsn");
    const opened: string[] = [];
    const restore = setNoteOpenImpl((p) => void opened.push(p));
    let closed = 0;
    const card = buildCiteCard("smith2020tsn", { close: () => closed++ });
    document.body.append(card);
    const [pdf, note] = [...card.querySelectorAll("button")];
    expect(pdf!.disabled).toBe(false);
    pdf!.click();
    note!.click();
    await new Promise((r) => setTimeout(r, 10));
    restore();
    expect(calls.filter((c) => c.type === "citeOpenPdf" || c.type === "citeLiteratureNote")).toEqual([
      { type: "citeOpenPdf", data: { citekey: "smith2020tsn" } },
      { type: "citeLiteratureNote", data: { citekey: "smith2020tsn" } },
    ]);
    expect(opened).toEqual(["lit/smith2020tsn.md"]);
    expect(closed).toBe(2);
  });

  it("card of an unknown key says so and offers no PDF", async () => {
    await citeInfo("nope");
    const card = buildCiteCard("nope");
    expect(card.textContent).toContain("No entry for “nope”");
    expect(card.textContent).toContain("Not in your Zotero library");
    expect(card.querySelector<HTMLButtonElement>("button")!.disabled).toBe(true);
  });

  it("names a missing Better BibTeX in the popup and the hover card", async () => {
    offline = true;
    bbtMissing = true;
    const { res } = await complete("x @doe", 6);
    expect(res!.options.at(-2)!.label).toContain("Better BibTeX is not installed");
    expect(res!.options.at(-2)!.label).not.toContain("Zotero offline");
    await citeInfo("nope");
    const card = buildCiteCard("nope");
    expect(card.textContent).toContain("Better BibTeX is not installed or enabled");
    expect(card.textContent).not.toContain("not reachable");
  });

  it("offline: says Zotero is not reachable (not 'not in your library') and Open PDF is disabled, also for a cached entry", async () => {
    offline = true;
    await citeInfo("nope");
    const card = buildCiteCard("nope");
    expect(card.textContent).toContain("Zotero is not reachable");
    expect(card.textContent).toContain("Cannot look up “nope”");
    expect(card.textContent).not.toContain("Not in your Zotero library");
    expect(card.textContent).not.toContain("No entry for");
    const pdf = [...card.querySelectorAll("button")].find((b) => b.textContent === "Open PDF")!;
    expect(pdf.disabled).toBe(true);
    // An entry that is known (cache) but Zotero is down: the PDF cannot be opened either.
    resetCiteCache();
    await citeInfo("smith2020tsn");
    const known = buildCiteCard("smith2020tsn");
    const pdf2 = [...known.querySelectorAll("button")].find((b) => b.textContent === "Open PDF")!;
    expect(pdf2.disabled).toBe(true);
    expect(pdf2.title).toMatch(/not reachable/);
  });

  it("'Citation: Show Details' finds the key at the cursor and opens the card tooltip", async () => {
    const text = "plain [@smith2020tsn; @doe1999ebpf] and @doe1999ebpf";
    const v = mk(text, 25);
    expect(citationKeyAt(v.state, 25)!.key).toBe("doe1999ebpf");
    expect(citationKeyAt(v.state, 3)).toBeNull();
    expect(citationKeyAt(v.state, 8)!.key).toBe("smith2020tsn");
    expect(showCitationDetails(v)).toBe(true);
    await new Promise((r) => setTimeout(r, 10));
    expect(document.querySelector(".y-cite-card")?.textContent).toContain("Extended Berkeley Packet Filters");
    v.dispatch({ selection: EditorSelection.cursor(2) });
    expect(showCitationDetails(v)).toBe(false);
  });
});
