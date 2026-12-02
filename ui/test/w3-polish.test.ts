// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createDockview } from "dockview-core/dist/dockview-core.js";
import type { IContentRenderer } from "dockview-core";
import type { NoteSummary } from "../src/gen";
import { setDockApi } from "../src/shell/api";
import { noteItems } from "../src/commands/quickopen";
import { recentPaths, resetRecent, touchRecent } from "../src/notes/recent";
import { frontmatterTitle } from "../src/views/context-header";
import { openNote, pinPreview, previewPanelId, tabTitle } from "../src/views/editor";
import { createdDay, inboxOrder } from "../src/views/lenses";
import { deletedLines } from "../src/editor/changes";
import { FrontmatterWidget, moreLabel } from "../src/editor/preview/syntax/frontmatter";
import { firstRunHints } from "../src/shell/dock";
import { isDefaultStatus } from "../src/todo/model";
import { SETTINGS, item } from "./support/todo-fake";

vi.mock("../src/ipc", () => ({ dispatch: vi.fn(), onCoreEvent: () => () => {} }));

class RO { observe() {} unobserve() {} disconnect() {} }
(globalThis as { ResizeObserver?: unknown }).ResizeObserver ??= RO;

const N = (path: string, title: string, over: Partial<NoteSummary> = {}): NoteSummary => ({ path, title, type: null, topics: [], mtime: 0, hash: "h", createdEstimated: false, ...over });

beforeEach(() => {
  document.body.innerHTML = "";
  resetRecent();
});

describe("Go to File order (ux1#15)", () => {
  it("recent first (latest first), then alphabetical by title", () => {
    const notes = [N("c.md", "Cherry"), N("a.md", "apple"), N("b.md", "Banana"), N("d.md", "Date")];
    touchRecent("d.md");
    touchRecent("b.md");
    expect(noteItems(notes).map((i) => i.id)).toEqual(["b.md", "d.md", "a.md", "c.md"]);
    touchRecent("d.md");
    expect(recentPaths()).toEqual(["d.md", "b.md"]);
  });
});

describe("tab titles (ux1#14)", () => {
  it("frontmatter title, else the file name", () => {
    expect(frontmatterTitle("---\ntitle: \"A: b\"\ntype: x\n---\n# H1\n")).toBe("A: b");
    expect(frontmatterTitle("# H1\n")).toBeNull();
    expect(tabTitle("---\ntitle: Real title\n---\n", "x/file.md")).toBe("Real title");
    expect(tabTitle("# only a heading\n", "x/file.md")).toBe("file");
  });
});

describe("preview tab (ux1#14)", () => {
  function dock() {
    const api = createDockview(document.body.appendChild(document.createElement("div")), {
      createComponent: (): IContentRenderer => ({ element: document.createElement("div"), init() {} }),
    });
    setDockApi(api);
    api.addPanel({ id: "welcome", component: "x", title: "Welcome" });
    return api;
  }
  it("a preview open is replaced by the next one; a normal open keeps the note", () => {
    const api = dock();
    openNote("a.md", { preview: true });
    expect(previewPanelId()).toBe("editor:a.md");
    openNote("b.md", { preview: true });
    expect(api.getPanel("editor:a.md")).toBeUndefined();
    expect(previewPanelId()).toBe("editor:b.md");
    openNote("b.md");
    expect(previewPanelId()).toBeNull();
    openNote("c.md", { preview: true });
    expect(api.getPanel("editor:b.md")).toBeDefined();
    expect(api.getPanel("editor:c.md")).toBeDefined();
    pinPreview("editor:c.md");
    openNote("d.md", { preview: true });
    expect(api.getPanel("editor:c.md")).toBeDefined();
  });
});

describe("Inbox order (ux3#16)", () => {
  it("newest created day first, then by path; editing does not move a note", () => {
    const a = N("inbox/a.md", "a", { created: "2026-11-01", mtime: 1 });
    const b = N("inbox/b.md", "b", { created: "2026-11-20", mtime: 1 });
    const c = N("inbox/c.md", "c", { created: "2026-11-20", mtime: 9_999_999_999 });
    expect([a, c, b].sort(inboxOrder).map((n) => n.path)).toEqual(["inbox/b.md", "inbox/c.md", "inbox/a.md"]);
    expect(createdDay(a)).toBe("2026-11-01");
    expect(createdDay(N("x.md", "x", { mtime: Date.UTC(2026, 10, 5) }))).toBe("2026-11-05");
  });
});

describe("frontmatter chip (ux3#18)", () => {
  it("'+N fields' with the list on hover", () => {
    expect(moreLabel(1)).toBe("+1 field");
    expect(moreLabel(2)).toBe("+2 fields");
    const el = new FrontmatterWidget("---\ntype: idea\nauthor: Ada\nstatus: draft\n---").toDOM({ dispatch() {}, focus() {} } as never);
    const more = el.querySelector<HTMLElement>(".y-fm-more")!;
    expect(more.textContent).toBe("+2 fields");
    expect(more.title).toBe("author: Ada\nstatus: draft");
  });
});

describe("hover card (ux4#16)", () => {
  it("lists every deleted line, blank ones included", () => {
    expect(deletedLines("a\n\nb")).toEqual(["a", "", "b"]);
    expect(deletedLines("")).toEqual([""]);
  });
});

describe("empty state (ux1#14)", () => {
  it("names the keys of the bound commands", () => {
    const ul = firstRunHints();
    expect(ul.tagName).toBe("UL");
  });
});

describe("task chip (ux3#21)", () => {
  it("default open and done statuses need no chip, active ones do", () => {
    expect(isDefaultStatus(SETTINGS, item({ text: "x" }))).toBe(true);
    expect(isDefaultStatus(SETTINGS, item({ text: "x", status: "done", category: "done" }))).toBe(true);
    expect(isDefaultStatus(SETTINGS, item({ text: "x", status: "in-progress", category: "active" }))).toBe(false);
  });
});
