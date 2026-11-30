// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { redo, undo } from "@codemirror/commands";
import type { SaveResult, SaveTransport } from "../src/editor/autosave";
import type { EditorController } from "../src/editor/controller";
import { btn, EditorFixture } from "./support/editor-fixture";
import { listMarks } from "../src/editor/marks";
import { emitCoreEvent } from "../src/ipc";
import { overwrittenList, clearOverwritten } from "../src/editor/overwritten";

interface Call {
  version: number;
  base: string;
  force: boolean;
  text: string;
}
function fakeTransport() {
  const calls: Call[] = [];
  const transport: SaveTransport = {
    async save(_id, version, base, force, text): Promise<SaveResult> {
      calls.push({ version, base, force, text });
      return { kind: "saved", version, hash: `saved${calls.length}` };
    },
  };
  return { transport, calls };
}

const fx = new EditorFixture();
const docText = (c: EditorController): string => c.view.state.sliceDoc();
const edit = (c: EditorController, at: number, s: string): void => c.view.dispatch({ changes: { from: at, insert: s } });
const AGENT = { kind: "socket", op: "replace", client: "claude-code", at: 1000 } as const;
const changed = (id: number, hash: string, text: string | null): void => emitCoreEvent({ type: "docChanged", data: { id, hash, text, origin: AGENT } });
const toasts = (): string => [...document.querySelectorAll(".y-toast")].map((t) => t.textContent).join("|");

beforeEach(async () => {
  vi.useFakeTimers();
  document.body.innerHTML = "";
  clearOverwritten();
  const { installCoreEvents } = await import("../src/editor/controllers");
  installCoreEvents();
});
afterEach(() => {
  fx.disposeAll();
  vi.useRealTimers();
});

/** The ux4#2 scenario: note v3 = "a\nb\nc\n", user types X, the agent writes v4 = "a\nB\nc\n", the user clicks Reload. */
function reloaded() {
  const f = fakeTransport();
  const c = fx.make({ docId: 1, text: "a\nb\nc\n", transport: f.transport });
  edit(c, 2, "X");
  changed(1, "h2", "a\nB\nc\n");
  btn(c, "Reload").click();
  return { f, c };
}

describe("0.4 Reload is an external boundary (D93)", () => {
  it("marks only the lines the agent changed and attribute them to the agent, not to reload", () => {
    const { c } = reloaded();
    expect(docText(c)).toBe("a\nB\nc\n");
    const marks = listMarks(c.view.state);
    expect(marks).toHaveLength(1);
    expect(c.view.state.sliceDoc(marks[0]!.from, marks[0]!.to)).toBe("B");
    expect(marks[0]!.info?.origin).toMatchObject({ kind: "socket", client: "claude-code", op: "replace" });
    expect(marks[0]!.info?.prevText).toBe("b");
  });

  it("marks the agent's lines even when the discarded buffer differed on the same line", () => {
    const f = fakeTransport();
    const c = fx.make({ docId: 1, text: "a\nb\nc\n", transport: f.transport });
    c.view.dispatch({ changes: { from: 2, insert: "USER " } }); // "a\nUSER b\nc\n"
    changed(1, "h2", "a\nB\nc\n");
    btn(c, "Reload").click();
    expect(listMarks(c.view.state).map((m) => c.view.state.sliceDoc(m.from, m.to))).toEqual(["B"]);
    expect(listMarks(c.view.state)[0]!.info?.prevText).toBe("b");
  });

  it("tells the user that Ctrl+Z brings their edits back", () => {
    reloaded();
    expect(toasts()).toMatch(/Ctrl\+Z/);
  });

  it("undo past the boundary pauses autosave and raises the conflict banner with the agent text as disk side", async () => {
    const { f, c } = reloaded();
    undo(c.view);
    expect(docText(c)).toBe("a\nXb\nc\n");
    expect(c.bannerKind).toBe("conflict");
    expect(c.diskText).toBe("a\nB\nc\n");
    expect(c.banner.text).toMatch(/undid/i);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(f.calls).toHaveLength(0);
    c.view.dom.dispatchEvent(new FocusEvent("focusout"));
    await vi.advanceTimersByTimeAsync(10_000);
    expect(f.calls).toHaveLength(0);
  });

  it("redo returns to the agent's text and clears the banner without saving older text", async () => {
    const { f, c } = reloaded();
    undo(c.view);
    redo(c.view);
    expect(docText(c)).toBe("a\nB\nc\n");
    expect(c.bannerKind).toBe("none");
    await vi.advanceTimersByTimeAsync(10_000);
    expect(f.calls.every((x) => x.text === "a\nB\nc\n")).toBe(true);
  });

  it("Keep this version forces a save on the pre-conflict base and lists the agent's text as overwritten", async () => {
    const { f, c } = reloaded();
    undo(c.view);
    btn(c, "Keep this version").click();
    await vi.advanceTimersByTimeAsync(0);
    expect(f.calls).toHaveLength(1);
    expect(f.calls[0]).toMatchObject({ force: true, base: "h2", text: "a\nXb\nc\n" });
    expect(c.bannerKind).toBe("none");
    expect(overwrittenList().map((o) => [o.path, o.text])).toEqual([["n.md", "a\nB\nc\n"]]);
  });

  it("Return to disk version restores the agent's text and saves nothing", async () => {
    const { f, c } = reloaded();
    undo(c.view);
    btn(c, "Return to disk version").click();
    expect(docText(c)).toBe("a\nB\nc\n");
    expect(c.bannerKind).toBe("none");
    await vi.advanceTimersByTimeAsync(10_000);
    expect(f.calls.every((x) => x.text === "a\nB\nc\n")).toBe(true);
  });
});

describe("0.3 Keep mine never discards the agent's text", () => {
  it("sends the pre-conflict base, records the overwrite and says where the copy is", async () => {
    const f = fakeTransport();
    const c = fx.make({ docId: 1, text: "a\nb\nc\n", transport: f.transport });
    edit(c, 2, "X");
    changed(1, "h2", "a\nB\nc\n");
    btn(c, "Keep mine").click();
    await vi.advanceTimersByTimeAsync(0);
    expect(f.calls[0]).toMatchObject({ force: true, base: "h1" });
    const o = overwrittenList();
    expect(o).toHaveLength(1);
    expect(o[0]).toMatchObject({ path: "n.md", text: "a\nB\nc\n" });
    expect(o[0]!.origin).toMatchObject({ client: "claude-code" });
    expect(toasts()).toMatch(/copy/i);
  });
});
