// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { facetSuggestions, openQuickOpen, type QuickOpenDeps } from "../src/commands/quickopen";
import { isTight } from "../src/shell/fuzzy";
import { openQuickInput } from "../src/shell/quickinput";
import { pickGroup } from "../src/todo/prompts";
import { TodoStore } from "../src/todo/store";
import { FakeTodo } from "./support/todo-fake";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { markdown } from "@codemirror/lang-markdown";
import { findHeading, focusEditor } from "../src/editor/navigate";
import type { NoteSummary } from "../src/gen";

(Range.prototype as unknown as { getClientRects: () => unknown[] }).getClientRects ??= () => [];
(Range.prototype as unknown as { getBoundingClientRect: () => unknown }).getBoundingClientRect ??= () => ({ top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 });
const tick = () => new Promise((r) => setTimeout(r, 0));
const flush = async () => {
  for (let i = 0; i < 6; i++) await tick();
};
const input = () => document.querySelector<HTMLInputElement>(".y-qi-input")!;
const rows = () => [...document.querySelectorAll<HTMLElement>(".y-qi-row")].map((r) => r.querySelector(".y-qi-label")!.textContent);
const details = () => [...document.querySelectorAll<HTMLElement>(".y-qi-row")].map((r) => r.querySelector(".y-qi-detail")?.textContent);
const key = (k: string, init: KeyboardEventInit = {}) => input().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, ...init }));
const type = async (v: string) => {
  input().value = v;
  input().dispatchEvent(new Event("input", { bubbles: true }));
  await flush();
};
const N = (path: string, title: string, type: string | null = null, topics: string[] = [], mtime = 0): NoteSummary => ({ path, title, type, topics, mtime, hash: "h", createdEstimated: false });
const NOTES = [N("projects/tsn/overview.md", "TSN overview", "note", ["tsn"], 5), N("thesis/outline.md", "Thesis outline", "note", ["thesis"], 4), N("meetings/cqf.md", "CQF vs TAS", "meeting", ["tsn", "tas"], 3)];
const FACETS = { types: [{ name: "note", count: 2 }, { name: "meeting", count: 1 }], topics: [{ name: "tsn", count: 2 }, { name: "tsn-extra", count: 1 }, { name: "thesis", count: 1 }], inbox: 0, indexing: false };

const deps = (over: Partial<QuickOpenDeps> = {}): QuickOpenDeps => ({
  notes: vi.fn(async () => ({ notes: NOTES, indexing: false })),
  facets: vi.fn(async () => FACETS),
  search: vi.fn(async () => ({ hits: [], total: 0, partial: false, indexing: false })),
  headings: vi.fn(async () => [
    { level: 1, text: "TSN overview", line: 1 },
    { level: 2, text: "Background", line: 5 },
    { level: 2, text: "Open questions", line: 12 },
  ]),
  open: vi.fn(),
  ...over,
});

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("quick-open with no result", () => {
  it("a word that matches nothing says what to try, and the row cannot be picked", async () => {
    const d = deps();
    openQuickOpen(d);
    await flush();
    await type("zzzzzz");
    expect(rows().length).toBe(1);
    expect(rows()[0]).toMatch(/^No matches for "zzzzzz" — try /);
    key("Enter");
    await flush();
    expect(d.open).not.toHaveBeenCalled();
  });

  it("a facet query without hits also gets a hint", async () => {
    openQuickOpen(deps());
    await flush();
    await type("type:meeting nosuchword");
    expect(rows()[0]).toMatch(/^No matches — try /);
  });
});

describe("quick-open facets", () => {
  it("`topic:ts` suggests values with counts; picking one continues the query", async () => {
    const d = deps();
    openQuickOpen(d);
    await flush();
    await type("topic:ts");
    expect(rows()).toEqual(["topic:tsn", "topic:tsn-extra"]);
    expect(details()).toEqual(["2 notes", "1 note"]);
    key("Enter");
    await flush();
    expect(input().value).toBe("topic:tsn ");
    expect(d.open).not.toHaveBeenCalled();
  });
  it("`topic:` lists every value; `type:` too; a prefix before the facet is kept", async () => {
    openQuickOpen(deps());
    await flush();
    await type("topic:");
    expect(rows()).toEqual(["topic:tsn", "topic:tsn-extra", "topic:thesis"]);
    await type("gate type:mee");
    expect(rows()).toEqual(["type:meeting"]);
    key("Enter");
    await flush();
    expect(input().value).toBe("gate type:meeting ");
  });
  it("folder values are counted from the note list", async () => {
    const f = facetSuggestions("folder:p", FACETS, NOTES)!;
    expect(f.map((i) => [i.label, i.detail])).toEqual([["folder:projects", "1 note"], ["folder:projects/tsn", "1 note"]]);
  });
  it("a complete value runs the search; facet rows keep path and type", async () => {
    const d = deps({ search: vi.fn(async () => ({ hits: [{ path: "meetings/cqf.md", title: "CQF vs TAS", type: "meeting", topics: [], line: 0, snippet: "" }], total: 1, partial: false, indexing: false })) });
    openQuickOpen(d);
    await flush();
    await type("topic:tsn");
    expect(d.search).toHaveBeenCalledWith("topic:tsn", 50);
    expect(rows()).toEqual(["CQF vs TAS"]);
    expect(details()).toEqual(["meetings/cqf.md · meeting"]);
  });
  it("an unknown value says so instead of listing nothing", async () => {
    openQuickOpen(deps());
    await flush();
    await type("topic:zzz");
    expect(rows()).toEqual(['No topic starting with "zzz"']);
  });
});

describe("quick-open text and headings", () => {
  it("title matches first, then body hits from the full-text index", async () => {
    const d = deps({
      search: vi.fn(async () => ({
        hits: [
          { path: "projects/tsn/overview.md", title: "TSN overview", type: "note", topics: [], line: 9, snippet: "gate control lists" },
          { path: "thesis/outline.md", title: "Thesis outline", type: "note", topics: [], line: 4, snippet: "gate control and drift" },
        ],
        total: 2,
        partial: false,
        indexing: false,
      })),
    });
    openQuickOpen(d);
    await flush();
    await type("gate control");
    expect(rows()).toEqual(["TSN overview", "Thesis outline"]);
    expect(details()[0]).toBe("in text · gate control lists");
    key("Enter");
    expect(d.open).toHaveBeenCalledWith("projects/tsn/overview.md", { line: 9 });
  });
  it("a body hit already listed by title is not repeated", async () => {
    const d = deps({ search: vi.fn(async () => ({ hits: [{ path: "projects/tsn/overview.md", title: "TSN overview", type: "note", topics: [], line: 9, snippet: "x" }], total: 1, partial: false, indexing: false })) });
    openQuickOpen(d);
    await flush();
    await type("overview");
    expect(rows()).toEqual(["TSN overview"]);
  });
  it("scattered-letter title matches are dropped", async () => {
    openQuickOpen(deps());
    await flush();
    await type("sched");
    expect(rows().filter((r) => !r!.startsWith("No matches"))).toEqual([]);
    await type("tsn");
    expect(rows()).toContain("TSN overview");
    expect(isTight([0, 4, 9], "abcdefghij")).toBe(false);
    expect(isTight([0, 2, 4], "a-b-c")).toBe(true); // word starts
  });
  it("`note#back` lists the headings that fit; picking jumps to the line", async () => {
    const d = deps();
    openQuickOpen(d);
    await flush();
    await type("overview#back");
    expect(rows()).toEqual(["TSN overview", "TSN overview › Background"]);
    expect(details()[1]).toBe("projects/tsn/overview.md · line 5");
    key("ArrowDown");
    key("Enter");
    expect(d.open).toHaveBeenCalledWith("projects/tsn/overview.md", { line: 5 });
  });
  it("findHeading matches a prefix or part of a heading", () => {
    const view = new EditorView({ state: EditorState.create({ doc: "# Title\n\n## Background and scope\n\ntext\n\n## Open questions\n", extensions: [markdown()] }) });
    expect(findHeading(view, "back")).toBe(9);
    expect(findHeading(view, "quest")).not.toBeNull();
    expect(findHeading(view, "zzz")).toBeNull();
  });
  it("focusEditor puts a never-placed cursor after the H1 and focuses; a placed cursor stays", () => {
    const host = document.body.appendChild(document.createElement("div"));
    const view = new EditorView({ parent: host, state: EditorState.create({ doc: "---\ntitle: x\n---\n# Heading\n\nbody\n", extensions: [markdown()] }) });
    focusEditor(view);
    expect(view.state.selection.main.head).toBe("---\ntitle: x\n---\n# Heading".length);
    expect(view.hasFocus).toBe(true);
    view.dispatch({ selection: { anchor: 3 } });
    focusEditor(view);
    expect(view.state.selection.main.head).toBe(3);
  });
});

describe("focus after a box closes", () => {
  it("Enter and Escape return focus to where the box was opened from; a blur keeps the new focus", async () => {
    const a = document.body.appendChild(document.createElement("button"));
    const b = document.body.appendChild(document.createElement("button"));
    a.focus();
    openQuickInput({ placeholder: "x", items: () => [{ id: "1", label: "one" }], onPick: () => {} });
    await flush();
    key("Enter");
    expect(document.activeElement).toBe(a);
    openQuickInput({ placeholder: "x", items: () => [{ id: "1", label: "one" }], onPick: () => {} });
    await flush();
    key("Escape");
    expect(document.activeElement).toBe(a);
    openQuickInput({ placeholder: "x", items: () => [{ id: "1", label: "one" }], onPick: () => {} });
    await flush();
    b.focus();
    expect(document.querySelector(".y-qi")).toBeNull();
    expect(document.activeElement).toBe(b);
  });
});

describe("task group picker", () => {
  it("lists matching groups first and offers 'Create group' last; creating picks the new group", async () => {
    const fake = new FakeTodo([]);
    const store = new TodoStore(fake);
    await store.refresh();
    const picked: string[] = [];
    pickGroup(store, null, (g) => picked.push(g));
    await flush();
    await type("pa");
    expect(rows()).toEqual(["Paper", 'Create group "pa"']);
    await type("Thesis");
    expect(rows()).toEqual(['Create group "Thesis"']);
    key("Enter");
    await flush();
    expect(fake.writes[0]).toMatchObject({ type: "todoGroupCreate", data: { name: "Thesis" } });
    expect(picked).toEqual(["thesis"]);
    expect(store.groups.map((g) => g.id)).toContain("thesis");
  });
  it("the group menu creates, renames and deletes groups", async () => {
    const fake = new FakeTodo([]);
    const store = new TodoStore(fake);
    await store.refresh();
    expect(await store.createGroup("Admin stuff")).toBe("admin-stuff");
    expect(await store.renameGroup("admin-stuff", "Admin")).toBe(true);
    expect(fake.writes.at(-1)).toMatchObject({ type: "todoGroupRename", data: { group: "admin-stuff", name: "Admin" } });
    expect(await store.deleteGroup("admin-stuff")).toBe(true);
    expect(store.groups.map((g) => g.id)).not.toContain("admin-stuff");
  });
});
