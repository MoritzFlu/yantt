// @vitest-environment jsdom
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { createDock, registerViews, type Dock } from "../src/shell/dock";
import { views } from "../src/registry";
import type { LayoutBackend } from "../src/shell/persist";
import { openInCenter } from "../src/shell/api";
import { activeEditor, setActiveController } from "../src/editor/controllers";
import { OutlineView } from "../src/views/outline";
import { EditorFixture } from "./support/editor-fixture";

class RO { observe() {} unobserve() {} disconnect() {} }
(globalThis as { ResizeObserver?: unknown }).ResizeObserver ??= RO;

const backend: LayoutBackend = { get: async () => ({ current: null, names: [] }), save: async () => {}, load: async () => null, remove: async () => undefined };
const fx = new EditorFixture();
let dock: Dock;
let nextId = 1;

beforeAll(() => {
  registerViews();
  for (const n of ["explorer", "outline", "backlinks"]) views.register(n, () => ({ id: n, mount() {}, dispose() {}, state: () => null }));
  // Like EditorPanel: creating the editor registers it and makes it the active one.
  views.register("editor", (p) => {
    const path = String((p as { path: string }).path);
    return {
      id: "editor",
      mount() {
        const c = fx.make({ path, docId: nextId++, text: `# Heading of ${path}\n\ntext\n` });
        setActiveController(c);
      },
      dispose() {},
      state: () => null,
    };
  });
});
beforeEach(async () => {
  document.body.innerHTML = "";
  const el = document.body.appendChild(document.createElement("div"));
  dock = createDock(el, () => {}, { backend, store: null });
  await dock.restore();
});
afterEach(() => {
  fx.disposeAll();
  setActiveController(null);
});

const open = (p: string) => openInCenter("editor:" + p, "editor", p, { path: p });
const headings = (o: HTMLElement) => [...o.querySelectorAll(".y-outline-item")].map((b) => b.textContent);

function outline(): { o: OutlineView; el: HTMLElement } {
  const o = new OutlineView();
  const el = document.body.appendChild(document.createElement("div"));
  o.mount(el);
  return { o, el };
}

describe("the active editor follows dockview's active panel", () => {
  it("tab click (API activation) switches the outline and the commands' editor", () => {
    open("a.md");
    open("b.md");
    const { o, el } = outline();
    expect(headings(el)).toEqual(["Heading of b.md"]);
    dock.api.getPanel("editor:a.md")!.api.setActive();
    expect(activeEditor()?.path).toBe("a.md");
    expect(headings(el)).toEqual(["Heading of a.md"]);
    o.dispose();
  });

  it("re-opening an open note (explorer double-click) follows", () => {
    open("a.md");
    open("b.md");
    const { o, el } = outline();
    open("a.md"); // existing panel is only activated
    expect(headings(el)).toEqual(["Heading of a.md"]);
    o.dispose();
  });

  it("non-editor panels keep the last editor", () => {
    open("a.md");
    open("b.md");
    dock.api.getPanel("editor:a.md")!.api.setActive();
    dock.api.getPanel("explorer")!.api.setActive();
    expect(activeEditor()?.path).toBe("a.md");
  });

  it("two splits: group switch changes the active editor", () => {
    open("a.md");
    open("b.md");
    const a = dock.api.getPanel("editor:a.md")!;
    const b = dock.api.getPanel("editor:b.md")!;
    b.api.moveTo({ group: b.group, position: "right" });
    expect(a.group).not.toBe(b.group);
    const { o, el } = outline();
    a.api.setActive();
    expect(headings(el)).toEqual(["Heading of a.md"]);
    b.api.setActive();
    expect(headings(el)).toEqual(["Heading of b.md"]);
    a.group.api.setActive();
    expect(activeEditor()?.path).toBe("a.md");
    o.dispose();
  });

  it("an editor whose tab is hidden behind another is not the active editor", () => {
    open("a.md");
    open("b.md");
    const a = fx.made.find((c) => c.path === "a.md")!;
    setActiveController(a); // stale: a's tab is not showing
    expect(activeEditor()).toBeNull();
  });

  it("jump on a stale outline entry activates the owning panel first", () => {
    open("a.md");
    open("b.md");
    const { o } = outline();
    const a = fx.made.find((c) => c.path === "a.md")!;
    (o as unknown as { setView(v: unknown): void }).setView(a.view); // outline still shows a, b is on screen
    expect(dock.api.activePanel?.id).toBe("editor:b.md");
    o.jump(0);
    expect(dock.api.activePanel?.id).toBe("editor:a.md");
    expect(activeEditor()?.path).toBe("a.md");
    o.dispose();
  });

  it("marks the active editor's group in splits; a click in the Context bar keeps the mark", () => {
    open("a.md");
    open("b.md");
    const a = dock.api.getPanel("editor:a.md")!;
    const b = dock.api.getPanel("editor:b.md")!;
    b.api.moveTo({ group: b.group, position: "right" });
    const marked = () => dock.api.groups.filter((g) => g.element.classList.contains("y-active-editor-group"));
    a.api.setActive();
    expect(marked()).toEqual([a.group]);
    b.api.setActive();
    expect(marked()).toEqual([b.group]);
    dock.api.getPanel("explorer")!.api.setActive();
    expect(marked()).toEqual([b.group]);
    expect(document.querySelector(".y-dock, .dockview-theme-yantt")!.classList.contains("y-multi-editors")).toBe(true);
  });
});
