// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { undo } from "@codemirror/commands";
import { AutoSaver, type SaveResult, type SaveTransport } from "../src/editor/autosave";
import type { EditorController } from "../src/editor/controller";
import { btn, EditorFixture, META, type MakeOptions } from "./support/editor-fixture";
import { allTracked, controllerFor } from "../src/editor/controllers";
import { addExternalMarks, externalMarkCount } from "../src/editor/marks";
import { emitCoreEvent, setInvoke } from "../src/ipc";
import { notePath } from "../src/editor/preview/note-path";
import { commands, runCommand, views } from "../src/registry";
import { setDockApi } from "../src/shell/api";
import { registerEditorView } from "../src/views/editor";
import { defaultLensDeps } from "../src/views/lenses";

interface Call {
  version: number;
  base: string;
  force: boolean;
  text: string;
}

function fakeTransport(result: (c: Call, n: number) => SaveResult = (c, n) => ({ kind: "saved", version: c.version, hash: `saved${n}` })) {
  const calls: Call[] = [];
  const transport: SaveTransport = {
    async save(_id, version, base, force, text) {
      const c = { version, base, force, text };
      calls.push(c);
      return result(c, calls.length);
    },
  };
  return { transport, calls };
}

const fx = new EditorFixture();
const make = (transport: SaveTransport, text = "a\nb\nc\n", id = 1, extra: MakeOptions = {}) => fx.make({ docId: id, text, transport, ...extra });

const docText = (c: EditorController): string => c.view.state.sliceDoc();
const edit = (c: EditorController, at: number, s: string): void => c.view.dispatch({ changes: { from: at, insert: s } });
const changed = (id: number, hash: string, text: string | null): void => emitCoreEvent({ type: "docChanged", data: { id, hash, text, origin: { kind: "external", op: null, client: null, at: 1 } } });

beforeEach(async () => {
  vi.useFakeTimers();
  document.body.innerHTML = "";
  const { installCoreEvents } = await import("../src/editor/controllers");
  installCoreEvents();
});
afterEach(() => {
  fx.disposeAll();
  setDockApi(undefined);
  vi.useRealTimers();
});

describe("clean document, docChanged", () => {
  it("applies one undoable transaction, adds marks, never saves", async () => {
    const f = fakeTransport();
    const c = make(f.transport);
    changed(1, "h2", "a\nB\nc\n");
    expect(docText(c)).toBe("a\nB\nc\n");
    expect(c.base).toBe("h2");
    expect(c.dirty()).toBe(false);
    expect(externalMarkCount(c.view)).toBe(1);
    expect(c.view.dom.querySelector(".y-mark-external")?.textContent).toBe("B");
    expect(c.banner.shown).toBe(false);
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.calls.length).toBe(0);
    undo(c.view);
    expect(docText(c)).toBe("a\nb\nc\n");
  });

  it("handles pure insertions and deletions of lines", () => {
    const c = make(fakeTransport().transport);
    changed(1, "h2", "a\nb\nx\ny\nc\n");
    expect(docText(c)).toBe("a\nb\nx\ny\nc\n");
    changed(1, "h3", "a\nc\n");
    expect(docText(c)).toBe("a\nc\n");
    changed(1, "h4", "a\nc\nz");
    expect(docText(c)).toBe("a\nc\nz");
    changed(1, "h5", "z");
    expect(docText(c)).toBe("z");
  });

  it("not UTF-8 shows a banner with Reload disabled", () => {
    const c = make(fakeTransport().transport);
    changed(1, "h2", null);
    expect(c.banner.text).toBe("Changed on disk (not UTF-8 text)");
    expect(btn(c, "Reload").disabled).toBe(true);
    expect(btn(c, "Keep mine").disabled).toBe(false);
  });
});

describe("dirty document, docChanged", () => {
  it("shows the conflict banner and pauses autosave", async () => {
    const f = fakeTransport();
    const c = make(f.transport);
    edit(c, 2, "X");
    changed(1, "h2", "a\nB\nc\n");
    expect(c.banner.shown).toBe(true);
    expect(c.banner.bar.getAttribute("role")).toBe("alert");
    expect(docText(c)).toBe("a\nXb\nc\n");
    expect(c.diskText).toBe("a\nB\nc\n");
    edit(c, 0, "Y");
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.calls.length).toBe(0);
    expect(c.dirty()).toBe(true);
  });

  it("Show changes toggles an inline diff", () => {
    const c = make(fakeTransport().transport);
    edit(c, 2, "X");
    changed(1, "h2", "a\nB\nc\n");
    expect(c.banner.diffPane.hidden).toBe(true);
    btn(c, "Show changes").click();
    expect(c.banner.diffPane.hidden).toBe(false);
    const lines = [...c.banner.diffPane.children].map((d) => d.textContent);
    expect(lines).toContain("- Xb");
    expect(lines).toContain("+ B");
    btn(c, "Show changes").click();
    expect(c.banner.diffPane.hidden).toBe(true);
  });

  it("Reload (Alt+R) takes the disk text; Ctrl+Z restores mine", async () => {
    const f = fakeTransport();
    const c = make(f.transport);
    edit(c, 2, "X");
    changed(1, "h2", "a\nB\nc\n");
    c.view.dom.dispatchEvent(new KeyboardEvent("keydown", { key: "r", altKey: true, bubbles: true }));
    expect(docText(c)).toBe("a\nB\nc\n");
    expect(c.base).toBe("h2");
    expect(c.banner.shown).toBe(false);
    expect(c.dirty()).toBe(false);
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.calls.length).toBe(0);
    undo(c.view);
    expect(docText(c)).toBe("a\nXb\nc\n");
    // D93: undoing past the reload does not save silently over the newer disk text.
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.calls.length).toBe(0);
    expect(c.bannerKind).toBe("conflict");
    expect(c.diskText).toBe("a\nB\nc\n");
  });

  it("Keep mine saves with force on the pre-conflict base (D92) and closes the banner", async () => {
    const f = fakeTransport();
    const c = make(f.transport);
    edit(c, 2, "X");
    changed(1, "h2", "a\nB\nc\n");
    c.view.dom.dispatchEvent(new KeyboardEvent("keydown", { key: "k", altKey: true, bubbles: true }));
    await vi.advanceTimersByTimeAsync(0);
    expect(f.calls.length).toBe(1);
    expect(f.calls[0]).toMatchObject({ force: true, base: "h1", text: "a\nXb\nc\n" });
    expect(c.base).toBe("saved1");
    expect(c.banner.shown).toBe(false);
    expect(docText(c)).toBe("a\nXb\nc\n");
  });

  it("Keep mine shows one toast with Undo, which puts the other text back", async () => {
    document.body.innerHTML = "";
    const f = fakeTransport();
    const c = make(f.transport);
    edit(c, 2, "X");
    changed(1, "h2", "a\nB\nc\n");
    await c.keepMine();
    const t = [...document.querySelectorAll(".y-toast")];
    expect(t.length).toBe(1);
    expect(t[0]!.textContent).toMatch(/Kept your version of .*saved as a copy/);
    t[0]!.querySelector<HTMLButtonElement>(".y-toast-action")!.click();
    expect(docText(c)).toBe("a\nB\nc\n");
  });

  it("Esc in the banner focuses the editor", () => {
    const c = make(fakeTransport().transport);
    edit(c, 2, "X");
    changed(1, "h2", "a\n");
    c.banner.bar.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(document.activeElement).toBe(c.view.contentDOM);
  });
});

describe("deleted on disk", () => {
  it("shows a banner; Save again forces", async () => {
    const f = fakeTransport();
    const c = make(f.transport);
    emitCoreEvent({ type: "docMissing", data: { id: 1 } });
    expect(c.banner.text).toBe("This note was deleted outside the app");
    edit(c, 2, "X");
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.calls.length).toBe(0);
    btn(c, "Save again").click();
    await vi.advanceTimersByTimeAsync(0);
    expect(f.calls.length).toBe(1);
    expect(f.calls[0]).toMatchObject({ force: true, base: "h1" });
    expect(c.banner.shown).toBe(false);
  });

  it("Close asks the panel to close", () => {
    const onCloseRequest = vi.fn();
    const c = make(fakeTransport().transport, "a\n", 1, { onCloseRequest });
    emitCoreEvent({ type: "docMissing", data: { id: 1 } });
    btn(c, "Close").click();
    expect(onCloseRequest).toHaveBeenCalledWith(c);
  });
});

describe("save conflict reply", () => {
  it("shows the conflict banner with the disk text", async () => {
    const f = fakeTransport(() => ({ kind: "conflict", disk: "hd", diskText: "disk\n" }));
    const c = make(f.transport);
    edit(c, 2, "X");
    await vi.advanceTimersByTimeAsync(1000);
    expect(f.calls.length).toBe(1);
    expect(c.banner.text).toBe("An external process changed this note while you had unsaved edits");
    expect(c.diskText).toBe("disk\n");
    expect(c.diskHash).toBe("hd");
    expect(docText(c)).toBe("a\nXb\nc\n");
    edit(c, 0, "Y");
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.calls.length).toBe(1);
  });

  it("missing reply shows the deleted banner", async () => {
    const f = fakeTransport(() => ({ kind: "missing" }));
    const c = make(f.transport);
    edit(c, 2, "X");
    await vi.advanceTimersByTimeAsync(1000);
    expect(c.banner.text).toBe("This note was deleted outside the app");
  });
});

describe("scroll position per tab", () => {
  it("is put back when a hidden tab shows again", () => {
    const sizes: Array<() => void> = [];
    const RO = class {
      constructor(cb: () => void) {
        sizes.push(cb);
      }
      observe() {}
      disconnect() {}
    };
    vi.stubGlobal("ResizeObserver", RO);
    try {
      const c = make(fakeTransport().transport, "x\n".repeat(200));
      const sc = c.view.scrollDOM;
      sc.scrollTop = 320;
      sc.dispatchEvent(new Event("scroll"));
      sc.scrollTop = 0; // what detaching does
      sizes.forEach((f) => f());
      expect(sc.scrollTop).toBe(320);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("deleted inside the app", () => {
  it("a retired controller shows no banner when the file disappears", async () => {
    const f = fakeTransport();
    const c = make(f.transport);
    c.retire();
    emitCoreEvent({ type: "docMissing", data: { id: 1 } });
    expect(c.banner.shown).toBe(false);
  });
});

describe("moved", () => {
  it("updates controller path and tab title", async () => {
    const setTitle = vi.fn();
    const updateParameters = vi.fn();
    setDockApi({ getPanel: (id: string) => (id === "editor:old.md" ? { api: { setTitle, updateParameters } } : undefined) } as never);
    setInvoke(async (_cmd, args) => {
      const cmd = (args as { cmd: { type: string } }).cmd;
      if (cmd.type === "open") {
        return { type: "opened", data: { id: 7, path: "old.md", text: "hi\n", meta: META, hash: "h1" } };
      }
      return { type: "ok" };
    });
    if (!views.get("editor")) registerEditorView();
    const view = views.get("editor")!({ path: "old.md" });
    const el = document.createElement("div");
    document.body.append(el);
    view.mount(el, {});
    await vi.advanceTimersByTimeAsync(0);
    const c = controllerFor(7)!;
    fx.made.push(c);
    expect(c.path).toBe("old.md");
    emitCoreEvent({ type: "docMoved", data: { id: 7, path: "sub/new.md" } });
    expect(c.path).toBe("sub/new.md");
    expect(c.view.state.facet(notePath)).toBe("sub/new.md");
    expect(setTitle).toHaveBeenCalledWith("new");
    expect(updateParameters).toHaveBeenCalledWith({ path: "sub/new.md" });
    expect(c.banner.shown).toBe(false);
    expect(allTracked().some((t) => t.path === "sub/new.md")).toBe(true);
    // the view disposes the controller through its own path
    fx.made.pop();
    view.dispose();
    await vi.advanceTimersByTimeAsync(0);
  });
  it("lens move of the open dirty note: docMoved retargets the tab and the next save is by id", async () => {
    const setTitle = vi.fn();
    const updateParameters = vi.fn();
    setDockApi({ getPanel: (id: string) => (id === "editor:inbox/a.md" ? { api: { setTitle, updateParameters } } : undefined) } as never);
    const sent: { type: string }[] = [];
    setInvoke(async (_cmd, args) => {
      const cmd = (args as { cmd: { type: string; data?: Record<string, unknown> } }).cmd;
      sent.push(cmd);
      if (cmd.type === "open") return { type: "opened", data: { id: 9, path: "inbox/a.md", text: "hi\n", meta: META, hash: "h1" } };
      if (cmd.type === "move") {
        // The core reports the rename to open documents before the reply.
        emitCoreEvent({ type: "docMoved", data: { id: 9, path: "ideas/a.md" } });
        return { type: "moved", data: { from: "inbox/a.md", to: "ideas/a.md", updated: 0, skipped: [] } };
      }
      return { type: "ok" };
    });
    if (!views.get("editor")) registerEditorView();
    const view = views.get("editor")!({ path: "inbox/a.md" });
    const el = document.createElement("div");
    document.body.append(el);
    view.mount(el, {});
    await vi.advanceTimersByTimeAsync(0);
    const c = controllerFor(9)!;
    fx.made.push(c);
    edit(c, 0, "X");
    await defaultLensDeps.move("inbox/a.md", "ideas/a.md", "h1");
    expect(c.path).toBe("ideas/a.md");
    expect(c.view.state.facet(notePath)).toBe("ideas/a.md");
    expect(setTitle).toHaveBeenCalledWith("a");
    expect(updateParameters).toHaveBeenCalledWith({ path: "ideas/a.md" });
    expect(c.view.state.doc.toString()).toBe("Xhi\n");
    fx.made.pop();
    view.dispose();
    await vi.advanceTimersByTimeAsync(0);
  });
});

describe("marks", () => {
  it("fade 10 s after being added while focused, then disappear", async () => {
    const c = make(fakeTransport().transport);
    c.view.focus();
    changed(1, "h2", "a\nB\nc\n");
    await vi.advanceTimersByTimeAsync(9999);
    expect(c.view.dom.querySelector(".y-mark-fading")).toBeNull();
    await vi.advanceTimersByTimeAsync(1);
    expect(c.view.dom.querySelector(".y-mark-fading")).not.toBeNull();
    await vi.advanceTimersByTimeAsync(600);
    expect(externalMarkCount(c.view)).toBe(0);
    expect(c.view.dom.querySelector(".y-mark-external")).toBeNull();
  });

  it("do not fade while the editor is unfocused", async () => {
    const c = make(fakeTransport().transport);
    changed(1, "h2", "a\nB\nc\n");
    await vi.advanceTimersByTimeAsync(30000);
    expect(externalMarkCount(c.view)).toBe(1);
    c.view.focus();
    await vi.advanceTimersByTimeAsync(10000);
    expect(c.view.dom.querySelector(".y-mark-fading")).not.toBeNull();
  });

  it("are removed by typing inside, kept by typing outside", () => {
    const c = make(fakeTransport().transport);
    changed(1, "h2", "a\nBBB\nc\n");
    expect(externalMarkCount(c.view)).toBe(1);
    edit(c, 0, "x");
    expect(externalMarkCount(c.view)).toBe(1);
    edit(c, 4, "y"); // inside "BBB" (doc is "xa\nBBB\nc\n")
    expect(externalMarkCount(c.view)).toBe(0);
  });

  it("addExternalMarks and the clear command", async () => {
    const c = make(fakeTransport().transport);
    c.view.focus();
    const { setActiveController } = await import("../src/editor/controllers");
    setActiveController(c);
    addExternalMarks(c.view, [{ from: 0, to: 1 }, { from: 2, to: 3 }]);
    expect(externalMarkCount(c.view)).toBe(2);
    if (!commands.has("editor.clearMarks")) registerEditorView();
    await runCommand("editor.clearMarks");
    expect(externalMarkCount(c.view)).toBe(0);
    setActiveController(null);
  });
});

describe("AutoSaver pause", () => {
  it("pause stops saves, dirty tracks edits, resume saves", async () => {
    const f = fakeTransport();
    const s = new AutoSaver(1, f.transport, () => "t");
    s.pause();
    s.edited();
    expect(s.dirty).toBe(true);
    await vi.advanceTimersByTimeAsync(5000);
    await s.flush();
    expect(f.calls.length).toBe(0);
    s.resume();
    await vi.advanceTimersByTimeAsync(1000);
    expect(f.calls.length).toBe(1);
    expect(s.dirty).toBe(false);
  });
});
