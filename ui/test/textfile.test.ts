// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const dispatchMock = vi.hoisted(() => vi.fn());
vi.mock("../src/ipc", () => ({ dispatch: dispatchMock, onCoreEvent: () => () => {} }));

import { EditorView } from "@codemirror/view";
import { searchPanelOpen } from "@codemirror/search";
import { openFind } from "../src/editor/find";
import { commands } from "../src/registry";
import { TextFileView } from "../src/views/textfile";
import { registerPreferenceCommands } from "../src/config";

const flush = async (): Promise<void> => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};
const H = "1".repeat(64);

let writes: Array<{ file: string; expect: string; text: string }>;
let answer: { ok: boolean; stale?: boolean; errors?: Array<{ key: string; message: string }> };

beforeEach(() => {
  document.body.innerHTML = "";
  writes = [];
  answer = { ok: true };
  dispatchMock.mockReset();
  dispatchMock.mockImplementation(async (c: { type: string; data: { file: string; expect: string; text: string } }) => {
    if (c.type === "readConfigText") return { type: "configText", data: { path: "/cfg/config.toml", text: "# comment\n[editor]\nfont_size = 17\n", hash: H, exists: true } };
    if (c.type === "writeConfigText") {
      writes.push(c.data);
      return { type: "settingsWritten", data: { result: { ok: answer.ok, hash: answer.ok ? "2".repeat(64) : null, stale: answer.stale ?? false, errors: answer.errors ?? [] } } };
    }
    return { type: "ok" };
  });
});

async function open(file: "config" | "userCss" = "config"): Promise<{ v: TextFileView; root: HTMLElement }> {
  const root = document.body.appendChild(document.createElement("div"));
  const v = new TextFileView(file);
  v.mount(root);
  await flush();
  return { v, root };
}

describe("plain-text settings file", () => {
  it("shows the raw text with line numbers, no Markdown preview", async () => {
    const { root } = await open();
    expect(root.querySelector(".cm-content")!.textContent).toContain("font_size = 17");
    expect(root.querySelector(".cm-lineNumbers")).not.toBeNull();
    // No heading decoration for the comment, no preview widgets.
    expect(root.querySelector(".cm-heading, .y-preview, h1")).toBeNull();
    expect(root.querySelector(".y-textfile-status")!.textContent).toBe("/cfg/config.toml");
  });

  it("has the find panel", async () => {
    const { root } = await open();
    const view = EditorView.findFromDOM(root.querySelector<HTMLElement>(".cm-editor")!)!;
    expect(openFind(view)).toBe(true);
    expect(searchPanelOpen(view.state)).toBe(true);
    expect(root.querySelector(".cm-search")).not.toBeNull();
  });

  it("saves the whole text with the file hash and then uses the new hash", async () => {
    const { v, root } = await open();
    const view = EditorView.findFromDOM(root.querySelector<HTMLElement>(".cm-editor")!)!;
    view.dispatch({ changes: { from: view.state.doc.length, insert: "# more\n" } });
    expect(root.querySelector(".y-textfile-status")!.textContent).toBe("Unsaved changes");
    await v.save();
    expect(writes).toEqual([{ file: "config", expect: H, text: "# comment\n[editor]\nfont_size = 17\n# more\n" }]);
    expect(root.querySelector(".y-textfile-status")!.textContent).toBe("Saved");
    view.dispatch({ changes: { from: 0, insert: "# x\n" } });
    await v.save();
    expect(writes[1]!.expect).toBe("2".repeat(64));
  });

  it("a refused write keeps the text and shows the reason", async () => {
    const { v, root } = await open();
    const view = EditorView.findFromDOM(root.querySelector<HTMLElement>(".cm-editor")!)!;
    answer = { ok: false, errors: [{ key: "", message: "line 2, column 1: invalid table header" }] };
    view.dispatch({ changes: { from: 0, insert: "[" } });
    await v.save();
    const s = root.querySelector<HTMLElement>(".y-textfile-status")!;
    expect(s.textContent).toBe("line 2, column 1: invalid table header");
    expect(s.classList.contains("y-set-error")).toBe(true);
    expect(view.state.doc.toString().startsWith("[")).toBe(true);
  });
});

describe("Preferences commands", () => {
  it("replace the toast-only commands: Settings has Ctrl+, and the section jumps; no Edit Statuses", () => {
    for (const c of commands.all()) if (c.id.startsWith("preferences.") || c.id.startsWith("zotero.")) commands.unregister(c.id);
    registerPreferenceCommands();
    const titles = Object.fromEntries(commands.all().filter((c) => c.id.startsWith("preferences.")).map((c) => [c.id, c.title]));
    expect(titles["preferences.settings"]).toBe("Preferences: Open Settings");
    expect(commands.get("preferences.settings")!.keybinding).toBe("Ctrl+,");
    expect(Object.keys(titles).sort()).toEqual(["preferences.appearance", "preferences.keymap", "preferences.settings", "preferences.tasks", "preferences.userCss", "preferences.zotero"]);
    expect(Object.values(titles).some((t) => /config\.toml|keymap\.toml/.test(t))).toBe(false);
    expect(commands.has("tasks.editStatuses")).toBe(false);
    expect(commands.has("zotero.test")).toBe(true);
  });
});
