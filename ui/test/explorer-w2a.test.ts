// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ExplorerTree } from "../src/views/explorer";
import { buildFileMenu, deleteItem, badMove, type FileOps } from "../src/views/filemenu";
import { closeContextMenu } from "../src/shell/contextmenu";
import { existingFirst } from "../src/shell/pickers";
import { isInfraPath, type LensDeps } from "../src/views/lenses";
import { resetNotesCache } from "../src/notes/cache";
import type { DirEntry, NoteSummary } from "../src/gen";

const tick = () => new Promise((r) => setTimeout(r, 0));
const flush = async () => {
  for (let i = 0; i < 8; i++) await tick();
};
const e = (path: string, isDir = false): DirEntry => ({ path, name: path.split("/").pop()!, isDir });

let fs: Record<string, DirEntry[]>;
const ops = (over: Partial<FileOps> = {}): FileOps => ({
  showInFileManager: vi.fn(async () => {}),
  move: vi.fn(async () => {}),
  listFolders: async () => ["a", "b", "literature"],
  copy: vi.fn(async () => {}),
  vaultRoot: () => "/v",
  mkdir: vi.fn(async () => {}),
  moveDir: vi.fn(async () => {}),
  trash: vi.fn(async () => "99/n.md"),
  restore: vi.fn(async () => {}),
  ...over,
});

async function mk(o: FileOps) {
  document.body.innerHTML = "";
  closeContextMenu();
  const root = document.createElement("div");
  document.body.append(root);
  const tree = new ExplorerTree(root, { list: async (d) => fs[d ?? ""] ?? [], open: vi.fn(), ops: o });
  await tree.load();
  return { root, tree };
}
const row = (root: HTMLElement, p: string) => root.querySelector<HTMLElement>(`[data-path="${p}"]`)!;
const treeKey = (root: HTMLElement, k: string) => root.querySelector(".y-tree")!.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
const toasts = () => [...document.querySelectorAll(".y-toast-text, .y-toast")].map((t) => t.textContent);

beforeEach(() => {
  fs = { "": [e("a", true), e("b", true), e("n.md"), e("o.md")], a: [e("a/x.md")], b: [] };
  document.body.innerHTML = "";
  localStorage.clear();
});

describe("pickers", () => {
  it("existing prefix matches come first, 'new' is the last row; no row when the text exists", () => {
    const r = existingFirst(["literature", "ideas", "reliable"], "lit", "folder");
    expect(r.map((i) => i.label)).toEqual(["literature", "lit"]);
    expect(r[1]!.detail).toBe("new folder");
    expect(existingFirst(["tsn", "ts-extra"], "ts", "topic").map((i) => i.label)).toEqual(["tsn", "ts-extra", "ts"]);
    expect(existingFirst(["tsn"], "tsn", "topic").map((i) => i.label)).toEqual(["tsn"]);
    expect(existingFirst(["tsn"], "zzz", "topic").map((i) => i.label)).toEqual(["zzz"]);
    expect(existingFirst(["x"], "q", "t", { create: false })).toEqual([]);
  });
  it("infrastructure paths", () => {
    expect(isInfraPath("todos/inbox.md")).toBe(true);
    expect(isInfraPath("templates/meeting.md")).toBe(true);
    expect(isInfraPath("x/y.md", "todos")).toBe(true);
    expect(isInfraPath("projects/a.md", "meeting")).toBe(false);
  });
});

describe("explorer file operations", () => {
  it("Delete trashes the selected note, selects the next row and offers Undo", async () => {
    const o = ops();
    const { root } = await mk(o);
    row(root, "n.md").click();
    await flush();
    fs[""] = [e("a", true), e("b", true), e("o.md")];
    treeKey(root, "Delete");
    await flush();
    expect(o.trash).toHaveBeenCalledWith("n.md");
    expect(row(root, "o.md").getAttribute("aria-selected")).toBe("true");
    expect(row(root, "n.md")).toBeNull();
    const undo = document.querySelector<HTMLElement>(".y-toast-act button")!;
    expect(toasts().join()).toContain("Deleted n.md");
    fs[""] = [e("a", true), e("b", true), e("n.md"), e("o.md")];
    undo.click();
    await flush();
    expect(o.restore).toHaveBeenCalledWith("99/n.md", "n.md");
    expect(row(root, "n.md").getAttribute("aria-selected")).toBe("true");
  });

  it("a listing change (an external event) keeps the selection and the focus on the same path", async () => {
    const { root, tree } = await mk(ops());
    row(root, "a").click();
    await flush();
    row(root, "a/x.md").click();
    expect(document.activeElement).toBe(row(root, "a/x.md"));
    fs["a"] = [e("a/w.md"), e("a/x.md")];
    await tree.refreshDir("a");
    expect(row(root, "a/x.md").getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(row(root, "a/x.md"));
  });

  it("a failed delete says so and changes nothing", async () => {
    const o = ops({ trash: vi.fn(async () => Promise.reject({ kind: "io", message: "denied" })) });
    const { root } = await mk(o);
    row(root, "n.md").click();
    treeKey(root, "Delete");
    await flush();
    expect(toasts().join()).toMatch(/Could not delete n\.md/);
    expect(row(root, "n.md")).not.toBeNull();
  });

  it("F2 renames a folder inline through moveDir", async () => {
    const o = ops();
    const { root } = await mk(o);
    row(root, "a").click();
    await flush();
    treeKey(root, "F2");
    const input = root.querySelector<HTMLInputElement>(".y-namefield-input")!;
    expect(input.value).toBe("a");
    input.value = "alpha";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(o.moveDir).toHaveBeenCalledWith("a", "alpha");
  });

  it("F2 renames a note and keeps the new slug name rule", async () => {
    const o = ops();
    const { root } = await mk(o);
    row(root, "n.md").click();
    treeKey(root, "F2");
    const input = root.querySelector<HTMLInputElement>(".y-namefield-input")!;
    input.value = "m";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(o.move).toHaveBeenCalledWith("n.md", "m.md");
  });

  it("New Folder Here (menu) creates the folder in the selected folder", async () => {
    const o = ops();
    const { root } = await mk(o);
    row(root, "a").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 5, clientY: 5 }));
    [...document.querySelectorAll<HTMLElement>(".y-menu-item")].find((i) => i.textContent === "New Folder Here")!.click();
    await flush();
    const input = document.querySelector<HTMLInputElement>(".y-namefield-input")!;
    input.value = "sub";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(o.mkdir).toHaveBeenCalledWith("a/sub");
  });

  it("an existing folder name is refused inline", async () => {
    const o = ops({ mkdir: vi.fn(async () => Promise.reject({ message: "a/sub already exists" })) });
    const { root, tree } = await mk(o);
    row(root, "a").click();
    await flush();
    tree.newFolderHere();
    const input = document.querySelector<HTMLInputElement>(".y-namefield-input")!;
    input.value = "sub";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(document.querySelector(".y-namefield-error")!.textContent).toMatch(/already exists/);
  });

  describe("drag and drop", () => {
    const drag = (root: HTMLElement, type: string, p: string) => {
      const ev = new Event(type, { bubbles: true, cancelable: true }) as Event & { dataTransfer?: unknown };
      ev.dataTransfer = { setData: () => {}, getData: () => p, effectAllowed: "" };
      return ev;
    };
    it("dropping a note on a folder moves it there (same op as Move to…)", async () => {
      const o = ops();
      const { root } = await mk(o);
      expect(row(root, "n.md").draggable).toBe(true);
      row(root, "n.md").dispatchEvent(drag(root, "dragstart", "n.md"));
      const over = drag(root, "dragover", "n.md");
      row(root, "b").dispatchEvent(over);
      expect(over.defaultPrevented).toBe(true);
      expect(row(root, "b").classList.contains("y-drop")).toBe(true);
      row(root, "b").dispatchEvent(drag(root, "drop", "n.md"));
      await flush();
      expect(o.move).toHaveBeenCalledWith("n.md", "b/n.md");
      expect(o.moveDir).not.toHaveBeenCalled();
    });
    it("dropping a folder uses moveDir; into itself or its own parent does nothing", async () => {
      const o = ops();
      const { root } = await mk(o);
      row(root, "a").click();
      await flush();
      row(root, "a").dispatchEvent(drag(root, "dragstart", "a"));
      const self = drag(root, "dragover", "a");
      row(root, "a").dispatchEvent(self);
      expect(self.defaultPrevented).toBe(false);
      row(root, "a").dispatchEvent(drag(root, "dragstart", "a"));
      row(root, "b").dispatchEvent(drag(root, "drop", "a"));
      await flush();
      expect(o.moveDir).toHaveBeenCalledWith("a", "b/a");
      // a note dropped on a sibling note lands in that note's folder; its own folder is a no-op
      row(root, "a/x.md")?.dispatchEvent(drag(root, "dragstart", "a/x.md"));
      row(root, "a/x.md")?.dispatchEvent(drag(root, "drop", "a/x.md"));
      await flush();
      expect(o.move).not.toHaveBeenCalled();
    });
    it("badMove: same folder, into itself, into a descendant", () => {
      expect(badMove({ path: "a/x.md", isDir: false }, "a")).toBe(true);
      expect(badMove({ path: "a", isDir: true }, "a/b")).toBe(true);
      expect(badMove({ path: "a", isDir: true }, "a")).toBe(true);
      expect(badMove({ path: "a", isDir: true }, null)).toBe(true);
      expect(badMove({ path: "a/x.md", isDir: false }, null)).toBe(false);
      expect(badMove({ path: "n.md", isDir: false }, "b")).toBe(false);
    });
    it("a failed move says why", async () => {
      const o = ops({ move: vi.fn(async () => Promise.reject({ message: "conflict: b/n.md exists" })) });
      const { root } = await mk(o);
      row(root, "n.md").dispatchEvent(drag(root, "dragstart", "n.md"));
      row(root, "b").dispatchEvent(drag(root, "drop", "n.md"));
      await flush();
      expect(toasts().join()).toMatch(/already there/);
    });
  });

  it("Move to… lists existing folders first and creates a new one only as the last row", async () => {
    const o = ops();
    const items = buildFileMenu({ path: "n.md", isDir: false }, { rename: vi.fn(), changed: vi.fn() }, o);
    items.find((i) => i.id === "move")!.run!();
    await flush();
    const input = document.querySelector<HTMLInputElement>(".y-qi-input")!;
    input.value = "lit";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await flush();
    expect([...document.querySelectorAll(".y-qi-label")].map((l) => l.textContent)).toEqual(["literature", "lit"]);
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(o.move).toHaveBeenCalledWith("n.md", "literature/n.md");
  });

  it("deleteItem shows Undo and restores to the old path", async () => {
    const o = ops();
    const changed = vi.fn();
    await deleteItem({ path: "a/x.md", isDir: false }, o, { rename: vi.fn(), changed });
    expect(changed).toHaveBeenCalledWith(["a"], null);
    document.querySelector<HTMLElement>(".y-toast-act button")!.click();
    await flush();
    expect(o.restore).toHaveBeenCalledWith("99/n.md", "a/x.md");
    expect(changed).toHaveBeenLastCalledWith(["a"], "a/x.md");
  });
});

describe("deleting an open note", () => {
  it("closes its tab before trashing; Undo restores the file and reopens the tab", async () => {
    const order: string[] = [];
    const o = ops({
      closeOpen: vi.fn(async () => {
        order.push("close");
        return ["a/x.md"];
      }),
      trash: vi.fn(async () => {
        order.push("trash");
        return "99/a/x.md";
      }),
      restore: vi.fn(async () => {
        order.push("restore");
      }),
      reopen: vi.fn(() => {
        order.push("reopen");
      }),
    });
    await deleteItem({ path: "a/x.md", isDir: false }, o, { rename: vi.fn(), changed: vi.fn() });
    expect(order).toEqual(["close", "trash"]);
    document.querySelector<HTMLElement>(".y-toast-act button")!.click();
    await flush();
    expect(order).toEqual(["close", "trash", "restore", "reopen"]);
    expect(o.reopen).toHaveBeenCalledWith(["a/x.md"]);
  });

  it("a failed delete puts the tab back", async () => {
    const o = ops({ closeOpen: vi.fn(async () => ["a/x.md"]), reopen: vi.fn(), trash: vi.fn(async () => Promise.reject({ kind: "io", message: "denied" })) });
    await deleteItem({ path: "a/x.md", isDir: false }, o, { rename: vi.fn() });
    expect(o.reopen).toHaveBeenCalledWith(["a/x.md"]);
  });
});

describe("lenses: focus, selection and infrastructure", () => {
  const N = (path: string, over: Partial<NoteSummary> = {}): NoteSummary => ({ path, title: path.replace(/^.*\//, "").replace(/\.md$/, ""), type: null, topics: [], mtime: 0, hash: `h-${path}`, ...over }) as NoteSummary;
  beforeEach(() => resetNotesCache());

  it("after a triage move the next inbox note is selected and the list has focus; todos/templates are not listed", async () => {
    let notes = [N("inbox/i1.md", { mtime: 9 }), N("inbox/i2.md", { mtime: 8 }), N("inbox/i3.md", { mtime: 7 }), N("todos/inbox.md", { type: "todos", mtime: 1 }), N("templates/m.md", { mtime: 1 })];
    const lens: LensDeps = {
      notes: async () => ({ notes, indexing: false }),
      facets: async () => ({ types: [], topics: [], inbox: 3, indexing: false }),
      search: async () => ({ hits: [], indexing: false }),
      setMeta: vi.fn(async () => undefined),
      move: vi.fn(async (from: string) => {
        notes = notes.filter((n) => n.path !== from);
      }),
    };
    document.body.innerHTML = "";
    const root = document.createElement("div");
    document.body.append(root);
    const tree = new ExplorerTree(root, { list: async () => [], open: vi.fn(), lens });
    await tree.setLens("Recent");
    expect([...root.querySelectorAll(".y-lens-panel [role=treeitem] .y-tree-name")].map((x) => x.textContent)).toEqual(["i1", "i2", "i3"]);
    await tree.setLens("Inbox");
    const rows = () => [...root.querySelectorAll<HTMLElement>(".y-lens-panel [role=treeitem]")];
    const panelTree = root.querySelector<HTMLElement>(".y-lens-panel .y-tree")!;
    panelTree.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    panelTree.dispatchEvent(new KeyboardEvent("keydown", { key: "m", bubbles: true, cancelable: true }));
    await flush();
    const input = document.querySelector<HTMLInputElement>(".y-qi-input")!;
    input.value = "ideas";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await flush();
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(lens.move).toHaveBeenCalledWith("inbox/i1.md", "ideas/i1.md", "h-inbox/i1.md");
    expect(rows().map((r) => r.querySelector(".y-tree-name")!.textContent)).toEqual(["i2", "i3"]);
    expect(rows()[0]!.getAttribute("aria-selected")).toBe("true");
    expect(document.activeElement).toBe(rows()[0]);
  });
});
