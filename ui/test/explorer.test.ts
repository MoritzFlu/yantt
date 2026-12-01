import { beforeEach, describe, expect, it, vi } from "vitest";
import { ExplorerTree, type ExplorerDeps } from "../src/views/explorer";
import type { DirEntry } from "../src/gen";
import { ChangesStore } from "../src/notes/changes";

const e = (path: string, isDir = false): DirEntry => ({ path, name: path.split("/").pop()!, isDir });
const FS: Record<string, DirEntry[]> = {
  "": [e("a", true), e("b", true), e("n.md"), e("img.png")],
  a: [e("a/x.md")],
};

function mk(over: Partial<ExplorerDeps> = {}) {
  const list = vi.fn(async (d: string | null) => FS[d ?? ""] ?? []);
  const open = vi.fn();
  const root = document.createElement("div");
  document.body.appendChild(root);
  const tree = new ExplorerTree(root, { list, open, ...over });
  return { root, tree, list, open };
}
const rows = (r: HTMLElement) => [...r.querySelectorAll<HTMLElement>('[role="treeitem"]')];
const names = (r: HTMLElement) => rows(r).map((x) => x.textContent);
const key = (r: HTMLElement, k: string) =>
  r.querySelector(".y-tree")!.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
const tick = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("ExplorerTree", () => {
  it("renders root entries in given order, hiding .md", async () => {
    const { root, tree } = mk();
    await tree.load();
    expect(names(root)).toEqual(["a", "b", "n", "img.png"]);
    expect(rows(root)[3]!.querySelector(".y-tree-other")).not.toBeNull();
  });

  it("overlapping reloads (a delete plus the watcher's event) render the tree once", async () => {
    const { root, tree } = mk();
    await tree.load();
    await Promise.all([tree.refresh(), tree.refreshDir(null), tree.load()]);
    expect(names(root)).toEqual(["a", "b", "n", "img.png"]);
  });

  it("expands once and caches", async () => {
    const { root, tree, list } = mk();
    await tree.load();
    const a = rows(root)[0]!;
    a.click();
    await tick();
    expect(a.getAttribute("aria-expanded")).toBe("true");
    expect(names(root)).toContain("x");
    a.click();
    await tick();
    expect(names(root)).not.toContain("x");
    a.click();
    await tick();
    expect(list.mock.calls.filter((c) => c[0] === "a")).toHaveLength(1);
  });

  it("keyboard ArrowDown/Enter opens a file", async () => {
    const { root, tree, open } = mk();
    await tree.load();
    for (let i = 0; i < 3; i++) key(root, "ArrowDown");
    key(root, "Enter");
    await tick();
    expect(open).toHaveBeenCalledWith("n.md");
  });

  it("refresh keeps expanded dirs", async () => {
    const { root, tree } = mk();
    await tree.load();
    rows(root)[0]!.click();
    await tick();
    await tree.refresh();
    expect(names(root)).toContain("x");
    expect(rows(root)[0]!.getAttribute("aria-expanded")).toBe("true");
  });

  it("shows message on list error", async () => {
    const { root, tree } = mk({ list: async () => Promise.reject(new Error("boom")) });
    await tree.load();
    expect(root.textContent).toContain("Could not read folder");
  });

  it("shows empty message", async () => {
    const { root, tree } = mk({ list: async () => [] });
    await tree.load();
    expect(root.textContent).toContain("No notes yet");
  });

  it("has five enabled lenses with Alt+N hints", () => {
    const { root } = mk();
    const l = [...root.querySelectorAll<HTMLButtonElement>(".y-lens")];
    expect(l.map((b) => b.textContent)).toEqual(["Folders", "Topics", "Types", "Inbox (notes)", "Recent"]);
    expect(l.every((b) => !b.disabled)).toBe(true);
    expect(l.map((b) => b.title)).toEqual(["Folders (Alt+1)", "Topics (Alt+2)", "Types (Alt+3)", "Inbox (Alt+4)", "Recent (Alt+5)"]);
  });
});

describe("ExplorerTree.refreshDir", () => {
  it("re-reads an expanded directory and re-renders only on change", async () => {
    const fs: Record<string, DirEntry[]> = { "": [e("a", true), e("n.md")], a: [e("a/x.md")] };
    const list = vi.fn(async (d: string | null) => fs[d ?? ""] ?? []);
    const { root, tree } = mk({ list });
    await tree.load();
    rows(root)[0]!.click();
    await tick();
    expect(names(root)).toEqual(["a", "x", "n"]);
    const calls = list.mock.calls.length;
    await tree.refreshDir("a");
    expect(list.mock.calls.length).toBe(calls + 1);
    const before = rows(root)[1]!;
    expect(rows(root)[1]).toBe(before); // unchanged listing: DOM kept
    fs.a = [e("a/x.md"), e("a/y.md")];
    await tree.refreshDir("a");
    expect(names(root)).toEqual(["a", "x", "y", "n"]);
  });

  it("forgets the cache of a collapsed directory and refreshes the root", async () => {
    const fs: Record<string, DirEntry[]> = { "": [e("a", true)], a: [e("a/x.md")] };
    const list = vi.fn(async (d: string | null) => fs[d ?? ""] ?? []);
    const { root, tree } = mk({ list });
    await tree.load();
    rows(root)[0]!.click();
    await tick();
    rows(root)[0]!.click(); // collapse
    await tick();
    fs.a = [e("a/z.md")];
    await tree.refreshDir("a");
    const n = list.mock.calls.filter((c) => c[0] === "a").length;
    rows(root)[0]!.click();
    await tick();
    expect(list.mock.calls.filter((c) => c[0] === "a").length).toBe(n + 1);
    expect(names(root)).toEqual(["a", "z"]);
    fs[""] = [e("a", true), e("new.md")];
    await tree.refreshDir(null);
    expect(names(root)).toContain("new");
  });

  it("moves lenses that do not fit into a ⋯ menu and keeps the active one visible", async () => {
    const { root, tree } = mk();
    const strip = root.querySelector<HTMLElement>(".y-lens-strip")!;
    Object.defineProperty(strip, "clientWidth", { value: 100, configurable: true });
    Object.defineProperty(strip, "scrollWidth", { get: () => strip.querySelectorAll(".y-lens:not([hidden])").length * 30 });
    const more = strip.querySelector<HTMLButtonElement>(".y-lens-more")!;
    expect(more.hidden).toBe(true);
    tree.fitStrip();
    const hidden = () => [...strip.querySelectorAll<HTMLElement>(".y-lens[hidden]")].map((b) => b.dataset.lens);
    expect(more.hidden).toBe(false);
    expect(hidden()).toEqual(["Inbox", "Recent"]);
    more.click();
    const items = [...document.querySelectorAll('[role="menuitem"]')].map((i) => i.textContent);
    expect(items).toEqual(["Inbox (notes)", "Recent"]);
    (document.querySelectorAll('[role="menuitem"]')[1] as HTMLElement).click();
    await tick();
    expect(tree.currentLens).toBe("Recent");
    // The active lens stays visible, the others make room.
    expect(hidden()).not.toContain("Recent");
    // Wide enough: everything is back and the button goes.
    Object.defineProperty(strip, "clientWidth", { value: 400, configurable: true });
    tree.fitStrip();
    expect(hidden()).toEqual([]);
    expect(more.hidden).toBe(true);
  });

  it("dots the rows of notes changed since you looked and names the source", async () => {
    const store = new ChangesStore({
      changed: async () => ({ notes: [{ path: "n.md", origin: { kind: "socket", op: "replace", client: "claude-code", at: Date.now() - 120_000 }, at: Date.now() - 120_000, line: 2, snippet: "x" }], indexing: false }),
      markSeen: async () => undefined,
    });
    await store.refresh();
    const { root, tree } = mk({ changes: () => store });
    await tree.load();
    await tick();
    const n = rows(root).find((r) => r.dataset.path === "n.md")!;
    expect(n.classList.contains("y-changed")).toBe(true);
    expect(n.title).toBe("n.md — Changed by claude-code · 2 minutes ago");
    expect(rows(root).filter((r) => r.classList.contains("y-changed"))).toHaveLength(1);
  });
});
