// @vitest-environment jsdom
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EditorState, EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { searchPanelOpen } from "@codemirror/search";
import { commands, runCommand } from "../src/registry";
import { bindingFor, setKeymap, terminalKeyPolicy } from "../src/shell/keys";
import { setActiveController } from "../src/editor/controllers";
import type { EditorController } from "../src/editor/controller";
import { registerFindCommands } from "../src/commands/find";
import { findKeymap, findSupport } from "../src/editor/find";

vi.mock("../src/ipc", () => ({ dispatch: vi.fn(), onCoreEvent: () => () => {} }));

(Range.prototype as unknown as { getClientRects: () => unknown[] }).getClientRects ??= () => [];
(Range.prototype as unknown as { getBoundingClientRect: () => unknown }).getBoundingClientRect ??= () => ({ top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 });
const flush = async () => {
  for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0));
};
const input = () => document.querySelector<HTMLInputElement>(".y-qi-input")!;
const rows = () => [...document.querySelectorAll<HTMLElement>(".y-qi-row")].map((r) => r.querySelector(".y-qi-label")!.textContent);
const details = () => [...document.querySelectorAll<HTMLElement>(".y-qi-row")].map((r) => r.querySelector(".y-qi-detail")?.textContent);
const type = async (v: string) => {
  input().value = v;
  input().dispatchEvent(new Event("input", { bubbles: true }));
  await flush();
};
const editor = (doc: string, from = 0, to = 0) => {
  const view = new EditorView({ state: EditorState.create({ doc, selection: EditorSelection.single(from, to), extensions: findSupport() }), parent: document.body.appendChild(document.createElement("div")) });
  return view;
};

beforeAll(() => registerFindCommands());
afterAll(() => {
  commands.unregister("editor.find");
});
beforeEach(() => {
  setKeymap([]);
  document.body.innerHTML = "";
});

describe("find in note", () => {
  it("registers editor.find on Ctrl+F, not global", () => {
    expect(bindingFor("editor.find")).toBe("Ctrl+F");
    expect(commands.get("editor.find")!.global).toBeFalsy();
    // In a terminal Ctrl+F stays readline's forward-char.
    expect(terminalKeyPolicy(new KeyboardEvent("keydown", { key: "f", ctrlKey: true }))).toBe("terminal");
  });

  it("editor.find opens the panel in the focused editor and is a no-op without one", async () => {
    await runCommand("editor.find");
    const view = editor("alpha beta");
    view.focus();
    expect(searchPanelOpen(view.state)).toBe(false);
    await runCommand("editor.find");
    expect(searchPanelOpen(view.state)).toBe(true);
    expect(view.dom.querySelector(".cm-search")).not.toBeNull();
  });

  it("falls back to the active note editor when no editor has the focus", async () => {
    const view = editor("alpha beta");
    setActiveController({ view, panelId: "p" } as unknown as EditorController);
    try {
      (document.activeElement as HTMLElement | null)?.blur?.();
      await runCommand("editor.find");
      expect(searchPanelOpen(view.state)).toBe(true);
    } finally {
      setActiveController(null);
    }
  });

  it("binds only the panel keys of the search keymap (no Mod-d, Mod-Shift-l, Mod-Alt-g, Mod-f)", () => {
    expect(findKeymap.map((b) => b.key).sort()).toEqual(["Escape", "F3", "Mod-g"]);
    const view = editor("foo foo foo", 0, 3);
    view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key: "d", ctrlKey: true, bubbles: true, cancelable: true }));
    expect(view.state.selection.ranges.length).toBe(1);
  });
});
