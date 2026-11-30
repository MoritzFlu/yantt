// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { EditorSelection, EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { BacklinksView, type BacklinksDeps } from "../src/views/backlinks";
import { contextSnapshot, installContextReplies } from "../src/commands/context";
import { setActiveController } from "../src/editor/controllers";
import { emitCoreEvent, setInvoke } from "../src/ipc";
import type { EditorController } from "../src/editor/controller";

const tick = () => new Promise((r) => setTimeout(r, 0));
const ctl = (path: string, doc: string, sel?: { anchor: number; head?: number }): EditorController => {
  const view = new EditorView({ state: EditorState.create({ doc, selection: sel ? EditorSelection.single(sel.anchor, sel.head ?? sel.anchor) : undefined }) });
  return { path, view } as unknown as EditorController;
};

afterEach(() => {
  setActiveController(null);
  document.body.textContent = "";
});

describe("backlinks panel", () => {
  const mkDeps = (over: Partial<BacklinksDeps> = {}): BacklinksDeps => ({
    fetch: vi.fn(async () => ({ backlinks: [{ path: "a/b.md", line: 4, wiki: true, snippet: "see [[x]] here" }, { path: "c.md", line: 1, wiki: false, snippet: "" }], indexing: false })),
    open: vi.fn(),
    ...over,
  });

  it("lists path and line of the active note's backlinks; click opens at the line", async () => {
    const deps = mkDeps();
    setActiveController(ctl("n.md", "x"));
    const v = new BacklinksView(deps);
    const host = document.body.appendChild(document.createElement("div"));
    v.mount(host);
    await tick();
    expect(deps.fetch).toHaveBeenCalledWith("n.md");
    const rows = [...host.querySelectorAll<HTMLElement>(".y-backlink")];
    expect(rows.map((r) => r.querySelector(".y-backlink-path")!.textContent)).toEqual(["a/b", "c"]);
    expect(rows[0]!.textContent).toContain("line 4");
    expect(rows[0]!.querySelector(".y-backlink-snippet")!.textContent).toBe("see [[x]] here");
    expect(rows[1]!.querySelector(".y-backlink-snippet")).toBeNull();
    rows[0]!.click();
    expect(deps.open).toHaveBeenCalledWith("a/b.md", { line: 4 });
    v.dispose();
  });

  it("refreshes on active editor change and on indexChanged", async () => {
    const deps = mkDeps();
    const v = new BacklinksView(deps);
    const host = document.body.appendChild(document.createElement("div"));
    v.mount(host);
    await tick();
    expect(host.querySelector(".y-backlinks")!.textContent).toContain("No note open");
    setActiveController(ctl("m.md", "x"));
    await tick();
    expect(deps.fetch).toHaveBeenLastCalledWith("m.md");
    emitCoreEvent({ type: "indexChanged", data: { generation: 3 } });
    await tick();
    expect(deps.fetch).toHaveBeenCalledTimes(2);
    v.dispose();
    emitCoreEvent({ type: "indexChanged", data: { generation: 4 } });
    await tick();
    expect(deps.fetch).toHaveBeenCalledTimes(2);
  });

  it("shows empty and indexing states", async () => {
    setActiveController(ctl("n.md", "x"));
    const host = document.body.appendChild(document.createElement("div"));
    const v = new BacklinksView(mkDeps({ fetch: async () => ({ backlinks: [], indexing: false }) }));
    v.mount(host);
    await tick();
    expect(host.querySelector(".y-backlinks")!.textContent).toBe("No backlinks");
    v.dispose();
    const v2 = new BacklinksView(mkDeps({ fetch: async () => ({ backlinks: [], indexing: true }) }));
    v2.mount(host);
    await tick();
    expect(host.querySelector(".y-backlinks")!.textContent).toBe("indexing…");
    v2.dispose();
  });
});

describe("context round trip", () => {
  it("replies to contextRequest with path, selection and 1-based cursor line", async () => {
    const sent: unknown[] = [];
    setInvoke(async (_c, a) => {
      sent.push(a!.cmd);
      return { type: "ok" };
    });
    const off = installContextReplies();
    setActiveController(ctl("n.md", "one\ntwo words\nthree", { anchor: 4, head: 7 }));
    emitCoreEvent({ type: "contextRequest", data: { id: 5 } });
    await tick();
    expect(sent).toEqual([{ type: "contextReply", data: { id: 5, path: "n.md", selection: "two", cursorLine: 2 } }]);
    off();
  });

  it("sends null fields without an active note or selection", async () => {
    expect(contextSnapshot()).toEqual({ path: null, selection: null, cursorLine: null });
    setActiveController(ctl("n.md", "a\nb", { anchor: 3 }));
    expect(contextSnapshot()).toEqual({ path: "n.md", selection: null, cursorLine: 2 });
  });
});
