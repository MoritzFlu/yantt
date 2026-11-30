// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { EditorFixture } from "./support/editor-fixture";
import { setActiveController, unregisterController } from "../src/editor/controllers";
import { OutlineView } from "../src/views/outline";
import { BacklinksView } from "../src/views/backlinks";
import { contextPath, createContextHeader, noteTitle, pinnedPath, setPinned } from "../src/views/context-header";

const fx = new EditorFixture();
afterEach(() => {
  setPinned(null);
  fx.disposeAll();
  setActiveController(null);
  document.body.innerHTML = "";
});

const NOTE_A = "---\ntitle: Alpha Note\n---\n# Other\n\n## A1\n";
const NOTE_B = "# Beta\n\n## B1\n\n## B2\n";

function two() {
  const a = fx.make({ path: "notes/a.md", docId: 1, text: NOTE_A });
  const b = fx.make({ path: "b.md", docId: 2, text: NOTE_B });
  return { a, b };
}

describe("noteTitle", () => {
  it("prefers frontmatter title, then the first H1, then the file stem", () => {
    expect(noteTitle(NOTE_A, "notes/a.md")).toBe("Alpha Note");
    expect(noteTitle('---\ntitle: "Quoted: x"\n---\nbody', "q.md")).toBe("Quoted: x");
    expect(noteTitle("intro\n\n# The H1 #\n", "x/h.md")).toBe("The H1");
    expect(noteTitle("```\n# code\n```\ntext", "dir/stem-name.md")).toBe("stem-name");
    expect(noteTitle("", "")).toBe("Untitled");
  });
});

describe("context header", () => {
  const head = (el: HTMLElement) => ({
    title: el.querySelector(".y-ctx-title")!.textContent,
    path: el.querySelector(".y-ctx-path")!.textContent,
    mode: el.dataset.mode,
  });

  it("names the active note and follows tab activation", () => {
    const { a, b } = two();
    setActiveController(a);
    const h = createContextHeader();
    expect(head(h.el)).toEqual({ title: "Alpha Note", path: "notes/a.md", mode: "follow" });
    setActiveController(b);
    expect(head(h.el)).toEqual({ title: "Beta", path: "b.md", mode: "follow" });
    h.dispose();
  });

  it("says so when no note is open", () => {
    const h = createContextHeader();
    expect(h.el.querySelector(".y-ctx-title")!.textContent).toBe("No note open");
    expect((h.el.querySelector(".y-ctx-pin") as HTMLButtonElement).disabled).toBe(true);
    h.dispose();
  });

  it("pinned shows the pin state and ignores tab switches", () => {
    const { a, b } = two();
    setActiveController(a);
    const h = createContextHeader();
    (h.el.querySelector(".y-ctx-pin") as HTMLButtonElement).click();
    expect(pinnedPath()).toBe("notes/a.md");
    expect(h.el.dataset.mode).toBe("pinned");
    expect(h.el.querySelector(".y-ctx-pin")!.getAttribute("aria-pressed")).toBe("true");
    setActiveController(b);
    setActiveController(null);
    setActiveController(b);
    expect(head(h.el).title).toBe("Alpha Note");
    expect(contextPath()).toBe("notes/a.md");
    (h.el.querySelector(".y-ctx-pin") as HTMLButtonElement).click();
    expect(head(h.el)).toEqual({ title: "Beta", path: "b.md", mode: "follow" });
    h.dispose();
  });

  it("the pin follows a rename and ends when the pinned note is closed", () => {
    const { a, b } = two();
    setActiveController(a);
    setPinned("notes/a.md");
    a.path = "notes/renamed.md";
    expect(pinnedPath()).toBe("notes/renamed.md");
    setActiveController(b);
    expect(contextPath()).toBe("notes/renamed.md");
    unregisterController(a);
    expect(pinnedPath()).toBeNull();
    expect(contextPath()).toBe("b.md");
    setPinned("not-open.md");
    expect(pinnedPath()).toBeNull();
  });

  it("a click on the name reveals the note", () => {
    const { a } = two();
    setActiveController(a);
    const open = vi.fn();
    const h = createContextHeader({ open });
    (h.el.querySelector(".y-ctx-name") as HTMLButtonElement).click();
    expect(open).toHaveBeenCalledWith("notes/a.md");
    h.dispose();
  });
});

describe("Context tabs refer to the pinned note", () => {
  it("outline lists the pinned note's headings after switching tabs; jump uses the pinned editor", () => {
    const { a, b } = two();
    setActiveController(a);
    const o = new OutlineView();
    const el = document.body.appendChild(document.createElement("div"));
    o.mount(el);
    const items = () => [...el.querySelectorAll(".y-outline-item")].map((x) => x.textContent);
    expect(items()).toEqual(["Other", "A1"]);
    setPinned("notes/a.md");
    setActiveController(b);
    expect(items()).toEqual(["Other", "A1"]);
    expect(el.querySelector(".y-ctx-title")!.textContent).toBe("Alpha Note");
    (el.querySelectorAll(".y-outline-item")[1] as HTMLElement).click();
    expect(a.view.state.selection.main.head).toBe(NOTE_A.indexOf("## A1"));
    setPinned(null);
    setActiveController(b);
    expect(items()).toEqual(["Beta", "B1", "B2"]);
    o.dispose();
  });

  it("outline keeps the reading position per editor across switches", () => {
    const { a, b } = two();
    setActiveController(a);
    const o = new OutlineView();
    const el = document.body.appendChild(document.createElement("div"));
    o.mount(el);
    const list = el.querySelector<HTMLElement>(".y-outline")!;
    Object.defineProperty(list, "clientHeight", { value: 100, configurable: true });
    list.scrollTop = 37;
    list.dispatchEvent(new Event("scroll"));
    setActiveController(b);
    list.scrollTop = 0;
    setActiveController(a);
    expect(list.scrollTop).toBe(37);
    o.dispose();
  });

  it("backlinks fetch for the pinned note", async () => {
    const { a, b } = two();
    setActiveController(a);
    const fetch = vi.fn(async () => ({ backlinks: [], indexing: false }));
    const v = new BacklinksView({ fetch, open: () => {} });
    const el = document.body.appendChild(document.createElement("div"));
    v.mount(el);
    setPinned("notes/a.md");
    setActiveController(b);
    await new Promise((r) => setTimeout(r, 0));
    expect(fetch).toHaveBeenLastCalledWith("notes/a.md");
    v.dispose();
  });
});
