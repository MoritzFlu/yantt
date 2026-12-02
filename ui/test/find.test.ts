// @vitest-environment jsdom
import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { EditorState, EditorSelection } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { searchPanelOpen } from "@codemirror/search";
import { commands, runCommand } from "../src/registry";
import { bindingFor, setKeymap, terminalKeyPolicy } from "../src/shell/keys";
import { setActiveController } from "../src/editor/controllers";
import type { EditorController } from "../src/editor/controller";
import { registerFindCommands, selectionQuery } from "../src/commands/find";
import { findKeymap, findSupport } from "../src/editor/find";
import { openVaultSearch, VAULT_SEARCH_DEBOUNCE_MS, type QuickOpenDeps } from "../src/commands/quickopen";

vi.mock("../src/ipc", () => ({ dispatch: vi.fn(), onCoreEvent: () => () => {} }));

(Range.prototype as unknown as { getClientRects: () => unknown[] }).getClientRects ??= () => [];
(Range.prototype as unknown as { getBoundingClientRect: () => unknown }).getBoundingClientRect ??= () => ({ top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 });
const flush = async () => {
  for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0));
  await new Promise((r) => setTimeout(r, 160));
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
  commands.unregister("search.vault");
});
beforeEach(() => {
  setKeymap([]);
  document.body.innerHTML = "";
});

describe("find commands", () => {
  it("register with their keys; only the vault search is global", () => {
    expect(bindingFor("editor.find")).toBe("Ctrl+F");
    expect(bindingFor("search.vault")).toBe("Ctrl+Shift+F");
    expect(commands.get("editor.find")!.global).toBeFalsy();
    expect(commands.get("search.vault")!.global).toBe(true);
    // In a terminal Ctrl+F stays readline's forward-char; Ctrl+Shift+F goes to the app.
    expect(terminalKeyPolicy(new KeyboardEvent("keydown", { key: "f", ctrlKey: true }))).toBe("terminal");
    expect(terminalKeyPolicy(new KeyboardEvent("keydown", { key: "F", ctrlKey: true, shiftKey: true }))).toBe("app");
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

  it("selectionQuery takes a one-line selection only", () => {
    expect(selectionQuery(null)).toBe("");
    expect(selectionQuery(editor("alpha beta", 0, 5))).toBe("alpha");
    expect(selectionQuery(editor("alpha\nbeta", 0, 8))).toBe("");
    expect(selectionQuery(editor("alpha", 2, 2))).toBe("");
  });
});

describe("find guards", () => {
  it("Ctrl+F does nothing while a quick input is open or a plain input has focus", async () => {
    const view = editor("alpha beta");
    setActiveController({ view, panelId: "p" } as unknown as EditorController);
    try {
      const field = document.body.appendChild(document.createElement("input"));
      field.focus();
      await runCommand("editor.find");
      expect(searchPanelOpen(view.state)).toBe(false);
      field.remove();
      const overlay = document.body.appendChild(document.createElement("div"));
      overlay.className = "y-modal-backdrop";
      view.focus();
      await runCommand("editor.find");
      expect(searchPanelOpen(view.state)).toBe(false);
    } finally {
      setActiveController(null);
    }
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

describe("vault search", () => {
  const deps = (): QuickOpenDeps => ({
    notes: vi.fn(async () => ({ notes: [], indexing: false })),
    search: vi.fn(async (q: string) => ({ hits: [{ path: "a.md", title: "A note", type: null, topics: [], line: 3, snippet: `the ${q} here` }], total: 1, partial: false, indexing: false })),
    open: vi.fn(),
  });

  it("sends every query of 2+ characters to the full-text search and opens the hit line", async () => {
    const d = deps();
    openVaultSearch(d, "gate");
    await flush();
    expect(input().value).toBe("gate");
    expect(d.search).toHaveBeenCalledWith("gate", 50);
    expect(rows()).toEqual(["A note"]);
    expect(details()[0]).toContain("the gate here");
    input().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(d.open).toHaveBeenCalledWith("a.md", { line: 3 });
  });

  it("debounces the core search and drops superseded queries", async () => {
    vi.useFakeTimers();
    try {
      const d = deps();
      openVaultSearch(d);
      await vi.advanceTimersByTimeAsync(0);
      for (const v of ["ga", "gat", "gate"]) {
        input().value = v;
        input().dispatchEvent(new Event("input", { bubbles: true }));
        await vi.advanceTimersByTimeAsync(50);
      }
      expect(d.search).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(VAULT_SEARCH_DEBOUNCE_MS);
      expect(d.search).toHaveBeenCalledTimes(1);
      expect(d.search).toHaveBeenCalledWith("gate", 50);
      expect(rows()).toEqual(["A note"]);
      expect(details()[0]).toContain("the gate here");
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not search one character", async () => {
    const d = deps();
    openVaultSearch(d);
    await flush();
    await type("g");
    expect(d.search).not.toHaveBeenCalled();
    expect(rows()[0]).toMatch(/at least 2/);
  });
});
