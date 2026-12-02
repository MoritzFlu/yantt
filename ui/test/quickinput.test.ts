import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../src/registry";
import { openQuickInput, type Item } from "../src/shell/quickinput";
import { openPalette, openQuickOpen, resetRecentCommands, type QuickOpenDeps } from "../src/commands/quickopen";
import { installKeybindings } from "../src/shell/keys";
import type { NoteSummary } from "../src/gen";

const tick = () => new Promise((r) => setTimeout(r, 0));
const input = () => document.querySelector<HTMLInputElement>(".y-qi-input")!;
const rows = () => [...document.querySelectorAll<HTMLElement>(".y-qi-row")].map((r) => r.querySelector(".y-qi-label")!.textContent);
const key = (k: string) => input().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
const type = (v: string) => {
  input().value = v;
  input().dispatchEvent(new Event("input", { bubbles: true }));
};
const ITEMS: Item[] = [
  { id: "1", label: "alpha" },
  { id: "2", label: "beta" },
  { id: "3", label: "gamma" },
];

beforeEach(() => {
  document.body.innerHTML = "";
  for (const c of commands.all()) (commands as unknown as { items: Map<string, unknown> }).items.delete(c.id);
  resetRecentCommands();
});

describe("quick input", () => {
  it("lists items, filters, highlights, and sets aria", async () => {
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick: () => {} });
    await tick();
    expect(rows()).toEqual(["alpha", "beta", "gamma"]);
    expect(input().getAttribute("role")).toBe("combobox");
    expect(input().getAttribute("aria-activedescendant")).toBe(document.querySelector('[aria-selected="true"]')!.id);
    type("bt");
    expect(rows()).toEqual(["beta"]);
    expect(document.querySelector("mark.y-qi-match")!.textContent).toBe("b");
  });

  it("navigates with wrap and Enter picks", async () => {
    const onPick = vi.fn();
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick });
    await tick();
    key("ArrowUp");
    key("Enter");
    expect(onPick).toHaveBeenCalledWith(ITEMS[2], "");
    expect(document.querySelector(".y-qi")).toBeNull();
  });

  it("Enter pressed while the items still load picks the first row once they are there", async () => {
    const onPick = vi.fn();
    openQuickInput({ placeholder: "p", items: () => new Promise<Item[]>((r) => setTimeout(() => r(ITEMS), 5)), onPick });
    key("Enter");
    expect(onPick).not.toHaveBeenCalled();
    await new Promise((r) => setTimeout(r, 20));
    expect(onPick).toHaveBeenCalledWith(ITEMS[0], "");
  });

  it("typing after a premature Enter cancels it", async () => {
    const onPick = vi.fn();
    openQuickInput({ placeholder: "p", items: () => new Promise<Item[]>((r) => setTimeout(() => r(ITEMS), 5)), onPick });
    key("Enter");
    type("g");
    await new Promise((r) => setTimeout(r, 20));
    expect(onPick).not.toHaveBeenCalled();
  });

  it("ArrowDown wraps to the first row", async () => {
    const onPick = vi.fn();
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick });
    await tick();
    key("ArrowDown");
    key("ArrowDown");
    key("ArrowDown");
    key("Enter");
    expect(onPick).toHaveBeenCalledWith(ITEMS[0], "");
  });

  it("Escape closes, click picks, outside click closes", async () => {
    const onPick = vi.fn();
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick });
    await tick();
    key("Escape");
    expect(document.querySelector(".y-qi")).toBeNull();
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick });
    await tick();
    document.querySelectorAll<HTMLElement>(".y-qi-row")[1]!.click();
    expect(onPick).toHaveBeenCalledWith(ITEMS[1], "");
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick });
    document.querySelector(".y-qi-backdrop")!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(document.querySelector(".y-qi")).toBeNull();
  });
});

describe("palette", () => {
  it("runs the picked command and lists recents first", async () => {
    const runs: string[] = [];
    for (const id of ["a", "b", "c"]) commands.register(id, { id, title: `Cmd ${id}`, run: () => void runs.push(id) });
    commands.register("hidden", { id: "hidden", title: "Hidden", when: () => false, run: () => {} });
    openPalette();
    await tick();
    expect(rows()).toEqual(["Cmd a", "Cmd b", "Cmd c"]);
    key("ArrowUp");
    key("Enter");
    await tick();
    expect(runs).toEqual(["c"]);
    openPalette();
    await tick();
    expect(rows()[0]).toBe("Cmd c");
  });

  it("shows every command (no 50 cap), grouped by category with headers, shortcut per row", async () => {
    for (let i = 0; i < 120; i++) {
      const cat = ["Zed", "Alpha", "Mid"][i % 3];
      commands.register(`c${i}`, { id: `c${i}`, title: `${cat}: Do ${i}`, run: () => {}, ...(i === 1 ? { keybinding: "Ctrl+Alt+Q" } : {}) });
    }
    commands.register("plain", { id: "plain", title: "Plain Thing", run: () => {} });
    openPalette();
    await tick();
    expect(rows()).toHaveLength(121);
    const headers = [...document.querySelectorAll(".y-qi-group")].map((h) => h.textContent);
    expect(headers).toEqual(["Alpha", "Mid", "Zed", "General"]);
    // The id is the row's tooltip; a binding shows as a right-aligned <kbd> only on its own row.
    expect(document.querySelector(".y-qi-row")!.getAttribute("title")).toMatch(/^c\d+$/);
    expect(document.querySelectorAll(".y-qi-key").length).toBeLessThanOrEqual(1);
    // A query is a flat list without headers but still unlimited.
    type("do");
    expect(rows()).toHaveLength(120);
    expect(document.querySelectorAll(".y-qi-group")).toHaveLength(0);
    // Headers are not options: arrow keys and aria-selected only count rows.
    type("");
    expect(document.querySelectorAll('[aria-selected="true"]')).toHaveLength(1);
    expect(document.querySelector(".y-qi-row")!.getAttribute("aria-selected")).toBe("true");
  });

  it("recent commands come first under a Recent header, without duplicates", async () => {
    commands.register("x", { id: "x", title: "Cat: X", run: () => {} });
    commands.register("y", { id: "y", title: "Cat: Y", run: () => {} });
    openPalette();
    await tick();
    key("ArrowDown");
    key("Enter");
    await tick();
    openPalette();
    await tick();
    expect(rows()).toEqual(["Cat: Y", "Cat: X"]);
    expect([...document.querySelectorAll(".y-qi-group")].map((h) => h.textContent)).toEqual(["Recent", "Cat"]);
  });

  it("caps recents at 5", async () => {
    for (let i = 0; i < 7; i++) commands.register(`c${i}`, { id: `c${i}`, title: `C${i}`, run: () => {} });
    for (let i = 0; i < 7; i++) {
      openPalette();
      await tick();
      type(`C${i}`);
      key("Enter");
      await tick();
    }
    openPalette();
    await tick();
    expect(rows().slice(0, 5)).toEqual(["C6", "C5", "C4", "C3", "C2"]);
    expect(rows().slice(5)).toEqual(["C0", "C1"]);
  });

  it("Ctrl+Shift+P opens it via the capture-phase key handler", async () => {
    const { registerQuickInputCommands } = await import("../src/commands/quickopen");
    registerQuickInputCommands({ notes: async () => ({ notes: [], indexing: false }), search: async () => ({ hits: [], total: 0, partial: false, indexing: false }), open: () => {} });
    const off = installKeybindings();
    const ta = document.createElement("div");
    document.body.append(ta);
    ta.addEventListener("keydown", (e) => e.stopPropagation());
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "P", ctrlKey: true, shiftKey: true, bubbles: true }));
    await tick();
    expect(input()).toBeTruthy();
    off();
  });
});

describe("quick open", () => {
  const N = (path: string, title: string, type: string | null = null, mtime = 0): NoteSummary => ({ path, title, type, topics: [], mtime, hash: "h", createdEstimated: false });
  const NOTES = [N("a/b/deep.md", "Deep Dive", "note", 3), N("top.md", "Top", null, 1), N("meeting-tsn.md", "TSN Sync", "meeting", 2)];
  const deps = (over: Partial<QuickOpenDeps> = {}): QuickOpenDeps => ({
    notes: vi.fn(async () => ({ notes: NOTES, indexing: false })),
    search: vi.fn(async () => ({ hits: [], total: 0, partial: false, indexing: false })),
    open: vi.fn(),
    ...over,
  });

  it("lists notes by title with path and type, alphabetical (recent ones first)", async () => {
    openQuickOpen(deps());
    await tick();
    expect(rows()).toEqual(["Deep Dive", "Top", "TSN Sync"]);
    expect(document.querySelector(".y-qi-detail")!.textContent).toBe("a/b/deep.md · note");
  });

  it("fuzzy matches title and path; pick opens", async () => {
    const d = deps();
    openQuickOpen(d);
    await tick();
    type("meet");
    expect(rows()).toEqual(["TSN Sync"]);
    key("Enter");
    expect(d.open).toHaveBeenCalledWith("meeting-tsn.md", undefined);
  });

  it("#heading suffix filters by the note part and passes the heading", async () => {
    const d = deps();
    openQuickOpen(d);
    await tick();
    type("deep#Intro");
    expect(rows()).toEqual(["Deep Dive"]);
    key("Enter");
    expect(d.open).toHaveBeenCalledWith("a/b/deep.md", { heading: "Intro" });
  });

  it("facet tokens use the core search and show snippets", async () => {
    const d = deps({
      search: vi.fn(async () => ({
        hits: [{ path: "x/m.md", title: "Meet", type: "meeting", topics: ["tsn"], line: 7, snippet: "about foo here" }],
        total: 1,
        partial: false,
        indexing: false,
      })),
    });
    openQuickOpen(d);
    await tick();
    type("type:meeting topic:tsn foo");
    await tick();
    expect(d.search).toHaveBeenCalledWith("type:meeting topic:tsn foo", 50);
    expect(rows()).toEqual(["Meet"]);
    expect(document.querySelector(".y-qi-detail")!.textContent).toBe("x/m.md · meeting · about foo here");
    key("Enter");
    expect(d.open).toHaveBeenCalledWith("x/m.md", { line: 7 });
  });

  it("`type:meeting foo` searches the core and opens the hit; line 0 opens without a jump", async () => {
    const d = deps({
      search: vi.fn(async () => ({
        hits: [{ path: "meeting-tsn.md", title: "TSN Sync", type: "meeting", topics: [], line: 0, snippet: "" }],
        total: 1,
        partial: false,
        indexing: false,
      })),
    });
    openQuickOpen(d);
    await tick();
    type("type:meeting foo");
    await tick();
    expect(d.search).toHaveBeenCalledWith("type:meeting foo", 50);
    expect(rows()).toEqual(["TSN Sync"]);
    key("Enter");
    expect(d.open).toHaveBeenCalledWith("meeting-tsn.md", undefined);
  });

  it("`Deep Dive#` with an empty heading opens the note without a heading", async () => {
    const d = deps();
    openQuickOpen(d);
    await tick();
    type("deep dive#");
    expect(rows()).toEqual(["Deep Dive"]);
    key("Enter");
    expect(d.open).toHaveBeenCalledWith("a/b/deep.md", undefined);
  });

  it("shows an indexing placeholder that cannot be picked", async () => {
    const d = deps({ notes: vi.fn(async () => ({ notes: [], indexing: true })) });
    openQuickOpen(d);
    await tick();
    expect(rows()).toEqual(["indexing…"]);
    key("Enter");
    expect(d.open).not.toHaveBeenCalled();
    expect(document.querySelector(".y-qi")).not.toBeNull();
  });

  it("'>' switches to command mode", async () => {
    const d = deps();
    commands.register("x", { id: "x", title: "Do X", run: () => {} });
    openQuickOpen(d);
    await tick();
    type(">");
    await tick();
    expect(rows()).toEqual(["Do X"]);
    type("");
    await tick();
    expect(rows()).toContain("Top");
  });
});
