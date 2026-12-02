import { beforeEach, describe, expect, it, vi } from "vitest";
import { ExplorerTree } from "../src/views/explorer";
import { createdLabel, type LensDeps } from "../src/views/lenses";
import { resetNotesCache, invalidateNotes } from "../src/notes/cache";
import type { NoteSummary } from "../src/gen";

const tick = () => new Promise((r) => setTimeout(r, 0));
const N = (path: string, over: Partial<NoteSummary> = {}): NoteSummary => ({ path, title: path.replace(/^.*\//, "").replace(/\.md$/, ""), type: null, topics: [], mtime: 0, hash: `h-${path}`, ...over }) as NoteSummary;

const NOTES = [
  N("projects/a.md", { type: "meeting", topics: ["tsn"], mtime: 5000 }),
  N("projects/b.md", { type: "note", topics: ["tsn", "satellites"], mtime: 3000 }),
  N("c.md", { mtime: 1000 }),
  N("inbox/i1.md", { mtime: 9000 }),
  N("inbox/i2.md", { mtime: 8000 }),
];

function mk(over: Partial<LensDeps> = {}) {
  const lens: LensDeps = {
    notes: vi.fn(async () => ({ notes: NOTES, indexing: false })),
    facets: vi.fn(async () => ({
      types: [{ name: "meeting", count: 1 }, { name: "note", count: 1 }],
      topics: [{ name: "tsn", count: 2 }, { name: "satellites", count: 1 }],
      inbox: 2,
      indexing: false,
    })),
    search: vi.fn(async (query: string) => ({
      hits: NOTES.filter((n) => query === 'topic:"tsn"' && n.topics.includes("tsn")).map((n) => ({ path: n.path, title: n.title, type: n.type, topics: n.topics, line: 0, snippet: "" })),
      indexing: false,
    })),
    setMeta: vi.fn(async () => undefined),
    move: vi.fn(async () => undefined),
    ...over,
  };
  const open = vi.fn();
  const root = document.createElement("div");
  document.body.appendChild(root);
  const tree = new ExplorerTree(root, { list: async () => [], open, lens });
  return { root, tree, lens, open };
}
const rows = (r: HTMLElement) => [...r.querySelectorAll<HTMLElement>(".y-lens-panel [role=treeitem]")];
const label = (el: HTMLElement) => el.querySelector(".y-tree-name")!.textContent;
const key = (r: HTMLElement, k: string) => r.querySelector(".y-lens-panel .y-tree")!.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));

beforeEach(() => {
  document.body.innerHTML = "";
  resetNotesCache();
});

describe("Explorer lenses", () => {
  it("Topics: groups with counts, untagged bucket, expand runs search topic:x", async () => {
    const { root, tree, lens } = mk();
    await tree.setLens("Topics");
    expect(rows(root).map((r) => `${label(r)}:${r.querySelector(".y-badge")!.textContent}`)).toEqual(["tsn:2", "satellites:1", "untagged:3"]);
    rows(root)[0]!.click();
    await tick();
    expect(lens.search).toHaveBeenCalledWith('topic:"tsn"', expect.any(Number));
    expect(rows(root).map(label)).toEqual(["tsn", "a", "b", "satellites", "untagged"]);
    rows(root).find((r) => label(r) === "untagged")!.click();
    await tick();
    expect(rows(root).slice(-3).map(label)).toEqual(["c", "i1", "i2"]);
  });

  it("Types: expands a type group via search type:x; clicking a note opens it", async () => {
    const { root, tree, lens, open } = mk({
      search: vi.fn(async () => ({ hits: [{ path: "projects/a.md", title: "a", type: "meeting", topics: [], line: 0, snippet: "" }], indexing: false }) as never),
    });
    await tree.setLens("Types");
    rows(root)[0]!.click();
    await tick();
    expect(lens.search).toHaveBeenCalledWith('type:"meeting"', expect.any(Number));
    rows(root)[1]!.click();
    expect(open).toHaveBeenCalledWith("projects/a.md");
  });

  const qi = () => document.querySelector<HTMLInputElement>(".y-qi-input")!;
  const typeIn = async (v: string) => {
    qi().value = v;
    qi().dispatchEvent(new Event("input", { bubbles: true }));
    await tick();
    await tick();
  };
  const enter = async () => {
    qi().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await tick();
    await tick();
  };

  it("created labels mark estimates", () => {
    const n = (over: Partial<NoteSummary>): NoteSummary => ({ path: "a.md", title: "a", type: null, topics: [], mtime: Date.UTC(2026, 0, 5), hash: "h", createdEstimated: false, ...over });
    expect(createdLabel(n({ created: "2026-01-02" }))).toBe("2026-01-02");
    expect(createdLabel(n({ created: "2026-01-03", createdEstimated: true }))).toBe("~2026-01-03");
    expect(createdLabel(n({}))).toBe("~2026-01-05");
  });

  it("Inbox: only inbox/ notes, newest first, badge count", async () => {
    const { root, tree } = mk();
    await tree.setLens("Inbox");
    expect(rows(root).map(label)).toEqual(["i1", "i2"]);
    await tick();
    expect(root.querySelector('[data-lens="Inbox"]')!.textContent).toBe("Inbox (2 notes)");
    expect([...root.querySelectorAll<HTMLButtonElement>(".y-triage-btn")].every((b) => !b.disabled)).toBe(true);
  });

  it("Inbox triage T sets the type with the hash from the list", async () => {
    const { root, tree, lens } = mk();
    await tree.setLens("Inbox");
    key(root, "ArrowDown");
    key(root, "t");
    await tick();
    await tick();
    await typeIn("meet");
    await enter();
    expect(lens.setMeta).toHaveBeenCalledWith("inbox/i1.md", "h-inbox/i1.md", "type", "meeting");
  });

  it("Inbox triage # adds a topic to the existing ones (free text allowed)", async () => {
    const notes = [N("inbox/i1.md", { topics: ["tsn"], mtime: 9 })];
    const { root, tree, lens } = mk({ notes: vi.fn(async () => ({ notes, indexing: false })) });
    await tree.setLens("Inbox");
    key(root, "ArrowDown");
    key(root, "#");
    await tick();
    await tick();
    await typeIn("brand new");
    await enter();
    expect(lens.setMeta).toHaveBeenCalledWith("inbox/i1.md", "h-inbox/i1.md", "topics", ["tsn", "brand new"]);
  });

  it("Inbox triage M moves to <folder>/<file>, folder from the list or typed", async () => {
    const { root, tree, lens } = mk();
    await tree.setLens("Inbox");
    key(root, "ArrowDown");
    key(root, "m");
    await tick();
    await tick();
    expect([...document.querySelectorAll(".y-qi-label")].map((l) => l.textContent)).toEqual(["inbox", "projects"]);
    await typeIn("/ideas/new/");
    await enter();
    expect(lens.move).toHaveBeenCalledWith("inbox/i1.md", "ideas/new/i1.md", "h-inbox/i1.md");
  });

  it("Inbox triage: a stale/conflict error invalidates the cache, refreshes and toasts", async () => {
    const { root, tree, lens } = mk({ move: vi.fn(async () => Promise.reject({ kind: "io", message: "stale: current=abc" })) });
    await tree.setLens("Inbox");
    key(root, "ArrowDown");
    key(root, "m");
    await tick();
    await tick();
    await typeIn("ideas");
    const before = (lens.notes as ReturnType<typeof vi.fn>).mock.calls.length;
    await enter();
    await tick();
    await tick();
    expect([...document.querySelectorAll(".y-toast")].map((t) => t.textContent)).toContain("The note changed on disk before your change was written. Select it again and retry.×");
    expect((lens.notes as ReturnType<typeof vi.fn>).mock.calls.length).toBeGreaterThan(before);
  });

  it("triage without a selected note toasts", async () => {
    const { root, tree } = mk();
    await tree.setLens("Inbox");
    root.querySelector<HTMLButtonElement>('[data-triage="t"]')!.click();
    await tick();
    expect([...document.querySelectorAll(".y-toast")].map((t) => t.textContent)).toContain("Select a note in the inbox first");
  });

  it("Recent: top 50 by mtime desc", async () => {
    const many = Array.from({ length: 60 }, (_, i) => N(`n${i}.md`, { mtime: i }));
    const { root, tree } = mk({ notes: vi.fn(async () => ({ notes: many, indexing: false })) });
    await tree.setLens("Recent");
    const r = rows(root);
    expect(r).toHaveLength(50);
    expect(label(r[0]!)).toBe("n59");
    expect(label(r[49]!)).toBe("n10");
  });

  it("shows indexing and refreshes when the index changes; Folders restores the tree", async () => {
    let indexing = true;
    const { root, tree } = mk({ notes: vi.fn(async () => ({ notes: indexing ? [] : NOTES, indexing })) });
    await tree.setLens("Recent");
    expect(root.querySelector(".y-lens-panel")!.textContent).toContain("indexing…");
    indexing = false;
    invalidateNotes();
    await tick();
    await tick();
    expect(rows(root).length).toBe(NOTES.length);
    await tree.setLens("Folders");
    expect(root.querySelector<HTMLElement>(".y-lens-panel")!.hidden).toBe(true);
    expect(root.querySelector<HTMLElement>(".y-tree")!.hidden).toBe(false);
    expect(root.querySelector(".y-lens.active")!.textContent).toBe("Folders");
  });
});
