// @vitest-environment jsdom
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { createDock, registerViews, type Dock } from "../src/shell/dock";
import { views } from "../src/registry";
import type { LayoutBackend } from "../src/shell/persist";

class RO { observe() {} unobserve() {} disconnect() {} }
(globalThis as { ResizeObserver?: unknown }).ResizeObserver ??= RO;

let saved: unknown = null;
const backend: LayoutBackend = {
  get: async () => ({ current: saved, names: [] }),
  save: async (_n, l) => {
    saved = l;
  },
  load: async () => null,
  remove: async () => undefined,
};
let dock: Dock;
let toggled: Array<[string, boolean]>;

beforeAll(() => {
  registerViews();
  for (const n of ["explorer", "outline", "backlinks"])
    views.register(n, () => ({ id: n, mount() {}, dispose() {}, state: () => null }));
});
beforeEach(async () => {
  document.body.innerHTML = "";
  saved = null;
  toggled = [];
  const el = document.createElement("div");
  document.body.appendChild(el);
  dock = createDock(el, (s, v) => toggled.push([s, v]), { backend, store: null });
  await dock.restore();
});

const visible = (id: string) => dock.api.getPanel(id)?.group.api.isVisible ?? false;

describe("closed side panels come back", () => {
  it("explorer", () => {
    expect(visible("explorer")).toBe(true);
    dock.api.getPanel("explorer")!.api.close();
    expect(dock.api.getPanel("explorer")).toBeUndefined();
    expect(dock.isHidden("left")).toBe(true);
    dock.toggle("left");
    expect(dock.api.getPanel("explorer")).toBeDefined();
    expect(visible("explorer")).toBe(true);
    expect(dock.isHidden("left")).toBe(false);
    expect(toggled.at(-1)).toEqual(["left", true]);
    dock.toggle("left");
    expect(dock.isHidden("left")).toBe(true);
  });

  it("terminal", () => {
    dock.api.getPanel("terminal")!.api.close();
    dock.toggle("bottom");
    expect(visible("terminal")).toBe(true);
    expect(dock.api.getPanel("terminal")!.group).not.toBe(dock.api.getPanel("welcome")!.group);
  });

  it("context bar: outline, backlinks, changes, tasks and git, together", () => {
    dock.api.getPanel("context")!.api.close();
    dock.api.getPanel("backlinks")!.api.close();
    dock.api.getPanel("changes")!.api.close();
    dock.api.getPanel("tasks")!.api.close();
    dock.api.getPanel("git")!.api.close();
    expect(dock.api.getPanel("context")).toBeUndefined();
    dock.toggle("right");
    expect(visible("context")).toBe(true);
    expect(dock.api.getPanel("backlinks")?.group).toBe(dock.api.getPanel("context")?.group);
    expect(dock.api.getPanel("changes")?.group).toBe(dock.api.getPanel("context")?.group);
    expect(dock.api.getPanel("tasks")?.group).toBe(dock.api.getPanel("context")?.group);
    expect(dock.api.getPanel("git")?.group).toBe(dock.api.getPanel("context")?.group);
  });

  it("outline closed alone: toggling keeps backlinks, ensurePanel-style re-add joins its group", () => {
    dock.api.getPanel("context")!.api.close();
    dock.toggle("right");
    expect(dock.api.getPanel("backlinks")).toBeDefined();
    expect(dock.isHidden("right")).toBe(false);
  });

  it("closing a panel reports the side as hidden", () => {
    toggled.length = 0;
    dock.api.getPanel("explorer")!.api.close();
    expect(toggled).toContainEqual(["left", false]);
  });

  it("layout saves and restores after a re-add", async () => {
    dock.api.getPanel("explorer")!.api.close();
    dock.toggle("left");
    const snap = dock.snapshot();
    expect(snap.hidden.left).toBe(false);
    dock.api.getPanel("explorer")!.api.close();
    expect(dock.apply(snap)).toBe(true);
    expect(visible("explorer")).toBe(true);
    // a stored layout without the explorer restores as closed rather than resetting
    dock.api.getPanel("explorer")!.api.close();
    const without = dock.snapshot();
    expect(dock.apply(without)).toBe(true);
    expect(dock.api.getPanel("explorer")).toBeUndefined();
    expect(dock.isHidden("left")).toBe(true);
  });

  it("the Ctrl+B commands use the same path", async () => {
    const { registerShellCommands } = await import("../src/shell/dock");
    const { runCommand } = await import("../src/registry");
    registerShellCommands(dock);
    dock.api.getPanel("explorer")!.api.close();
    await runCommand("view.toggle.sidebar");
    expect(visible("explorer")).toBe(true);
    vi.restoreAllMocks();
  });
});

describe("default sizes (Reset Layout bug)", () => {
  it("side sheets default to 280-320 px and the editor keeps the rest", async () => {
    const { SIDE_WIDTH, EDITOR_MIN, sideWidth } = await import("../src/shell/dock");
    expect(SIDE_WIDTH.left).toBeGreaterThanOrEqual(280);
    expect(SIDE_WIDTH.right).toBeLessThanOrEqual(320);
    expect(sideWidth("left", 1280)).toBe(SIDE_WIDTH.left);
    expect(sideWidth("right", 1280)).toBe(SIDE_WIDTH.right);
    // Sheets and editor fit at 1280, editor at least half.
    expect(1280 - SIDE_WIDTH.left - SIDE_WIDTH.right).toBeGreaterThan(640);
    expect(EDITOR_MIN).toBeGreaterThanOrEqual(320);
  });

  it("an absurd width (the 15 % bug) is replaced by the default; a sane one is kept", async () => {
    const { sideWidth, SIDE_MIN } = await import("../src/shell/dock");
    expect(sideWidth("right", 1280, 1100)).toBe(300);
    expect(sideWidth("right", 1280, 20)).toBe(300);
    expect(sideWidth("right", 1280, 350)).toBe(350);
    expect(sideWidth("left", 600)).toBe(240);
    expect(sideWidth("left", 300)).toBe(SIDE_MIN);
  });
});

describe("View: Reset Layout", () => {
  it("keeps open notes and never disposes the terminal; only the side sheets are rebuilt", () => {
    const disposed: string[] = [];
    for (const n of ["editor", "terminal"]) views.register(n, () => ({ id: n, mount() {}, dispose() { disposed.push(n); }, state: () => null }));
    dock.api.addPanel({ id: "editor:a.md", component: "editor", title: "a", params: { path: "a.md" }, position: { referencePanel: "welcome", direction: "within" } });
    dock.api.addPanel({ id: "editor:b.md", component: "editor", title: "b", params: { path: "b.md" }, position: { referencePanel: "welcome", direction: "right" } });
    dock.api.getPanel("explorer")!.api.close();
    dock.reset();
    expect(disposed).toEqual([]);
    expect(dock.api.getPanel("editor:a.md")).toBeDefined();
    expect(dock.api.getPanel("editor:b.md")).toBeDefined();
    expect(dock.api.getPanel("terminal")).toBeDefined();
    for (const id of ["explorer", "context", "backlinks", "tasks", "changes", "git"]) expect(dock.api.getPanel(id), id).toBeDefined();
    expect(visible("explorer")).toBe(true);
    expect(dock.isHidden("right")).toBe(true);
  });

  it("builds the default layout when nothing is left", () => {
    for (const p of [...dock.api.panels]) p.api.close();
    dock.reset();
    expect(dock.api.getPanel("welcome")).toBeDefined();
    expect(dock.api.getPanel("explorer")).toBeDefined();
  });

  it("the Context bar tabs have short titles and tooltips", () => {
    expect(dock.api.getPanel("backlinks")!.title).toBe("Links");
    expect(dock.api.panels.filter((p) => ["context", "backlinks", "tasks", "changes", "git"].includes(p.id)).length).toBe(5);
  });
});

describe("opening a note with no editor area left", () => {
  it("goes beside the Explorer, not into its tab group", async () => {
    const { openInCenter } = await import("../src/shell/api");
    if (!views.has("editor")) views.register("editor", () => ({ id: "editor", mount() {}, dispose() {}, state: () => null }));
    dock.api.getPanel("welcome")!.api.close();
    openInCenter("editor:a.md", "editor", "a", { path: "a.md" });
    expect(dock.api.getPanel("editor:a.md")!.group).not.toBe(dock.api.getPanel("explorer")!.group);
  });
});
