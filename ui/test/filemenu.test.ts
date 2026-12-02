// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { buildFileMenu, type FileOps } from "../src/views/filemenu";
import { ExplorerTree } from "../src/views/explorer";
import { closeContextMenu } from "../src/shell/contextmenu";
import type { DirEntry, GitRepoState } from "../src/gen";
import { GitStore, setGitStore } from "../src/git/store";

const ops = (over: Partial<FileOps> = {}): FileOps => ({
  showInFileManager: vi.fn(async () => {}),
  move: vi.fn(async () => {}),
  listFolders: async () => ["a", "b"],
  copy: vi.fn(async () => {}),
  vaultRoot: () => "/v",
  mkdir: vi.fn(async () => {}),
  moveDir: vi.fn(async () => {}),
  trash: vi.fn(async () => "123/n.md"),
  restore: vi.fn(async () => {}),
  ...over,
});
const hooks = { rename: vi.fn() };
const byId = (items: ReturnType<typeof buildFileMenu>, id: string) => items.find((i) => i.id === id)!;
const tick = () => new Promise((r) => setTimeout(r, 0));

describe("file menu: folder selection", () => {
  const r = (root: string, kind: GitRepoState["kind"]): GitRepoState => ({ root, mode: "shared", kind, branch: "main", upstream: null, ahead: 0, behind: 0, files: [], folders: null, metadata: "full", busy: false, error: null, conflicts: [], merging: false });
  it("offers Edit Folder Selection on the root folder of a plain repository only", () => {
    const s = new GitStore({ status: async () => [] });
    s.set([r("", "plain"), r("repos/d", "plain"), r("overleaf/p", "overleaf")]);
    setGitStore(s);
    const has = (path: string, isDir = true) => buildFileMenu({ path, isDir }, hooks, ops()).some((i) => i.id === "folderSelection");
    expect(has("repos/d")).toBe(true);
    expect(has("repos/d/sub")).toBe(false);
    expect(has("overleaf/p")).toBe(false);
    expect(has("repos/d", false)).toBe(false);
    setGitStore(null);
    expect(has("repos/d")).toBe(false);
  });
});

describe("file menu items", () => {
  it("enables rename/move/delete for notes and folders, not for other files", () => {
    const note = buildFileMenu({ path: "a/n.md", isDir: false }, hooks, ops());
    expect(byId(note, "rename").disabled).toBe(false);
    expect(byId(note, "move").disabled).toBe(false);
    const dir = buildFileMenu({ path: "a", isDir: true }, hooks, ops());
    expect(byId(dir, "rename").disabled).toBe(false);
    expect(byId(dir, "move").disabled).toBe(false);
    expect(byId(dir, "delete").disabled).toBe(false);
    expect(byId(buildFileMenu({ path: "img.png", isDir: false }, hooks, ops()), "delete").disabled).toBe(true);
    expect(byId(buildFileMenu({ path: "img.png", isDir: false }, hooks, ops()), "rename").disabled).toBe(true);
  });
  it("show in file manager and copy paths", async () => {
    const o = ops();
    const items = buildFileMenu({ path: "a/n.md", isDir: false }, hooks, o);
    byId(items, "show").run!();
    expect(o.showInFileManager).toHaveBeenCalledWith("a/n.md");
    byId(items, "copyPath").run!();
    byId(items, "copyAbs").run!();
    await tick();
    expect(o.copy).toHaveBeenCalledWith("a/n.md");
    expect(o.copy).toHaveBeenCalledWith("/v/a/n.md");
  });
  it("absolute path needs a known root", () => {
    const items = buildFileMenu({ path: "n.md", isDir: false }, hooks, ops({ vaultRoot: () => null }));
    expect(byId(items, "copyAbs").disabled).toBe(true);
  });
});

const e = (path: string, isDir = false): DirEntry => ({ path, name: path.split("/").pop()!, isDir });
const FS: Record<string, DirEntry[]> = { "": [e("a", true), e("n.md")], a: [e("a/x.md")] };

async function mk(o: FileOps) {
  document.body.innerHTML = "";
  closeContextMenu();
  const root = document.createElement("div");
  document.body.append(root);
  const tree = new ExplorerTree(root, { list: async (d) => FS[d ?? ""] ?? [], open: vi.fn(), ops: o });
  await tree.load();
  return { root, tree };
}
const rowOf = (root: HTMLElement, p: string) => root.querySelector<HTMLElement>(`[data-path="${p}"]`)!;

describe("explorer context menu", () => {
  it("opens on contextmenu, selects the row, lists the items", async () => {
    const { root, tree } = await mk(ops());
    rowOf(root, "n.md").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 10, clientY: 10 }));
    expect([...document.querySelectorAll(".y-menu-item")].map((i) => i.textContent)).toEqual([
      "Show in File Manager",
      "New Note Here",
      "New Folder Here",
      "Rename",
      "Move to…",
      "Delete",
      "Copy Path",
      "Copy Absolute Path",
    ]);
    expect(rowOf(root, "n.md").getAttribute("aria-selected")).toBe("true");
    expect(tree.selectedFolder()).toBeNull();
  });
  it("opens from the keyboard with Shift+F10", async () => {
    const { root } = await mk(ops());
    const row = rowOf(root, "a");
    row.click();
    await tick();
    row.dispatchEvent(new KeyboardEvent("keydown", { key: "F10", shiftKey: true, bubbles: true }));
    expect(document.querySelector('[role="menu"]')).not.toBeNull();
  });
  it("selectedFolder: folder row itself, note row parent", async () => {
    const { root, tree } = await mk(ops());
    rowOf(root, "a").click();
    await tick();
    expect(tree.selectedFolder()).toBe("a");
    rowOf(root, "a/x.md").click();
    expect(tree.selectedFolder()).toBe("a");
  });
  it("inline rename calls move with the same folder and .md", async () => {
    const o = ops();
    const { root } = await mk(o);
    rowOf(root, "n.md").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
    [...document.querySelectorAll<HTMLElement>(".y-menu-item")].find((i) => i.textContent === "Rename")!.click();
    const input = root.querySelector<HTMLInputElement>(".y-namefield-input")!;
    expect(input.value).toBe("n");
    input.value = "m";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await tick();
    expect(o.move).toHaveBeenCalledWith("n.md", "m.md");
  });
  it("rename collision stays open with an error", async () => {
    const o = ops({ move: async () => Promise.reject({ message: "conflict: m.md exists" }) });
    const { root } = await mk(o);
    rowOf(root, "n.md").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true }));
    [...document.querySelectorAll<HTMLElement>(".y-menu-item")].find((i) => i.textContent === "Rename")!.click();
    const input = root.querySelector<HTMLInputElement>(".y-namefield-input")!;
    input.value = "m";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await tick();
    expect(root.querySelector(".y-namefield-error")!.textContent).toMatch(/already exists/);
  });
});
