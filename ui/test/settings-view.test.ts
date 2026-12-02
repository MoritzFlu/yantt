// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Cmd, KeyBind, SettingDef, SettingsSnapshot, TodoStatus } from "../src/gen";

const dispatchMock = vi.hoisted(() => vi.fn());
vi.mock("../src/ipc", () => ({ dispatch: dispatchMock, onCoreEvent: () => () => {} }));
vi.mock("../src/todo/store", () => ({ todoStore: () => ({ refresh: async () => {} }) }));
vi.mock("../src/views/textfile", () => ({ openTextFile: vi.fn() }));

import { commands } from "../src/registry";
import { handleKey, keyTable, setKeymap } from "../src/shell/keys";
import { SettingsView } from "../src/views/settings/view";
import { GitStore, setGitStore } from "../src/git/store";
import type { GitRepoState } from "../src/gen";

const H = (n: number): string => String(n).padStart(64, "0");
const def = (key: string, section: string, label: string, kind: SettingDef["kind"], dflt: unknown, file: SettingDef["file"] = "config"): SettingDef => ({
  key,
  file,
  section,
  label,
  description: `help for ${label}`,
  kind,
  default: dflt,
  restart: false,
});
const st = (name: string, category: TodoStatus["category"], color: string, key: string | null): TodoStatus => ({ name, category, color, key });

let snap: SettingsSnapshot;
let calls: Array<Extract<Cmd, { type: "setSettings" }>["data"]>;
let refuse: { key: string; message: string }[] | null;

function resetCore(): void {
  snap = {
    schema: [
      def("editor.font_size", "Editor", "Font size", { type: "int", min: 8, max: 48 }, 17),
      def("zotero.url", "Zotero", "Zotero URL", { type: "url" }, "http://localhost:23119"),
      def("todo.dir", "Tasks", "Task folder", { type: "text" }, "todos", "notes"),
    ],
    values: [
      { key: "editor.font_size", value: null, effective: 17 },
      { key: "zotero.url", value: null, effective: "http://localhost:23119" },
      { key: "todo.dir", value: null, effective: "todos" },
    ],
    files: [
      { file: "config", path: "/cfg/config.toml", exists: true, hash: H(1), problem: null },
      { file: "keymap", path: "/cfg/keymap.toml", exists: true, hash: H(2), problem: null },
      { file: "notes", path: "/v/.notes.toml", exists: true, hash: H(3), problem: null },
      { file: "userCss", path: "/cfg/user.css", exists: false, hash: H(4), problem: null },
    ],
    statuses: [st("open", "open", "gray", "o"), st("done", "done", "green", "d")],
    statusesExplicit: false,
    binds: [],
    commands: [],
    lint: [],
    themeOverride: null,
    vault: "/v",
    warnings: [],
  };
  calls = [];
  refuse = null;
}

dispatchMock.mockImplementation(async (cmd: Cmd) => {
  switch (cmd.type) {
    case "getSettings":
      return { type: "settings", data: { settings: structuredClone(snap) } };
    case "listThemes":
      return { type: "themes", data: { themes: [{ id: "paper", title: "Paper", appearance: "light", builtin: true, swatches: [] }] } };
    case "setSettings": {
      const d = cmd.data;
      calls.push(d);
      const file = snap.files.find((f) => f.file === d.file)!;
      if (file.hash !== d.expect) return { type: "settingsWritten", data: { result: { ok: false, hash: file.hash, stale: true, errors: [{ key: "", message: "changed outside" }] } } };
      if (refuse) return { type: "settingsWritten", data: { result: { ok: false, hash: null, stale: false, errors: refuse } } };
      for (const e of d.edits) {
        if (e.type === "set") {
          const v = snap.values.find((x) => x.key === e.key)!;
          v.value = e.value;
          v.effective = e.value;
        } else if (e.type === "reset") {
          const v = snap.values.find((x) => x.key === e.key)!;
          v.value = null;
          v.effective = snap.schema.find((s) => s.key === e.key)!.default;
        } else if (e.type === "setBinds") snap.binds = e.binds as KeyBind[];
        else if (e.type === "setStatuses") {
          snap.statuses = e.statuses;
          snap.statusesExplicit = e.statuses.length > 0;
        }
      }
      file.hash = H(Number(file.hash) + 100);
      return { type: "settingsWritten", data: { result: { ok: true, hash: file.hash, stale: false, errors: [] } } };
    }
  }
  return { type: "ok" };
});

const flush = async (): Promise<void> => {
  for (let i = 0; i < 6; i++) await new Promise((r) => setTimeout(r, 0));
};

let view: SettingsView;
let host: HTMLElement;

async function mount(): Promise<void> {
  host = document.body.appendChild(document.createElement("div"));
  view = new SettingsView();
  view.mount(host);
  await flush();
}
const nav = async (section: string): Promise<void> => {
  host.querySelector<HTMLElement>(`[data-section="${section}"]`)!.click();
  await flush();
};
const row = (key: string): HTMLElement => host.querySelector<HTMLElement>(`[data-key="${key}"]`)!;
const change = async (input: HTMLInputElement | HTMLSelectElement, value: string): Promise<void> => {
  input.value = value;
  input.dispatchEvent(new Event("change", { bubbles: true }));
  await flush();
};

beforeEach(async () => {
  document.body.innerHTML = "";
  resetCore();
  setKeymap([]);
  for (const c of commands.all()) commands.unregister(c.id);
  await mount();
});
afterEach(() => view.dispose());

describe("Settings view", () => {
  it("lists the sections and shows General first", () => {
    const names = [...host.querySelectorAll(".y-settings-navitem")].map((b) => b.textContent);
    expect(names).toEqual(["General", "Editor", "Appearance", "Keybindings", "Tasks", "Git", "Zotero", "Lint", "Plots / Export", "User commands", "Advanced"]);
    expect(host.querySelector(".y-set-title")!.textContent).toBe("General");
    expect(host.querySelector(".y-settings-navitem.y-active")!.textContent).toBe("General");
  });

  it("the Git section lists the nested repositories with their folders and offers Add and Edit", async () => {
    const r = (over: Partial<GitRepoState>): GitRepoState => ({ root: "", mode: "backup", kind: "plain", branch: "main", upstream: null, ahead: 0, behind: 0, files: [], folders: null, metadata: "full", busy: false, error: null, conflicts: [], merging: false, ...over });
    const s = new GitStore({ status: async () => [] });
    s.set([r({}), r({ root: "repos/data", mode: "shared", folders: ["a", "b"] }), r({ root: "repos/all", mode: "shared" }), r({ root: "overleaf/p", mode: "shared", kind: "overleaf" })]);
    setGitStore(s);
    await nav("git");
    const rows = [...host.querySelectorAll<HTMLElement>(".y-set-repo")];
    expect(rows.map((x) => x.querySelector(".y-set-repo-name")!.textContent)).toEqual(["repos/data", "repos/all", "overleaf/p"]);
    expect(rows[0]!.textContent).toContain("folders: a, b");
    expect(rows[1]!.textContent).toContain("all folders");
    expect(rows[2]!.querySelector(".y-set-repo-edit")).toBeNull();
    expect(rows[0]!.querySelector(".y-set-repo-edit")!.textContent).toBe("Edit folders…");
    expect(host.querySelector(".y-set-repo-add")!.textContent).toBe("Add repository…");
    setGitStore(null);
  });

  it("a changed value is written with the file hash, marked modified and can be reset", async () => {
    await nav("editor");
    const r = row("editor.font_size");
    const input = r.querySelector<HTMLInputElement>("input")!;
    expect(input.value).toBe("17");
    expect(r.querySelector<HTMLElement>(".y-set-dot")!.hidden).toBe(true);
    await change(input, "20");
    expect(calls).toEqual([{ file: "config", expect: H(1), edits: [{ type: "set", key: "editor.font_size", value: 20 }] }]);
    expect(r.querySelector<HTMLElement>(".y-set-dot")!.hidden).toBe(false);
    r.querySelector<HTMLElement>(".y-set-reset")!.click();
    await flush();
    expect(calls[1]).toEqual({ file: "config", expect: H(101), edits: [{ type: "reset", key: "editor.font_size" }] });
    expect(input.value).toBe("17");
  });

  it("a refused value shows the core's message under the field and writes nothing", async () => {
    await nav("editor");
    refuse = [{ key: "editor.font_size", message: "must be between 8 and 48" }];
    const input = row("editor.font_size").querySelector<HTMLInputElement>("input")!;
    await change(input, "5");
    const err = row("editor.font_size").querySelector<HTMLElement>(".y-set-error")!;
    expect(err.hidden).toBe(false);
    expect(err.textContent).toBe("must be between 8 and 48");
    expect(snap.values[0]!.value).toBeNull();
    expect(document.querySelector(".y-toast-error")).toBeNull();
    refuse = null;
    await change(input, "21");
    expect(err.hidden).toBe(true);
  });

  it("a non-number is refused in the view without calling the core", async () => {
    await nav("editor");
    const input = row("editor.font_size").querySelector<HTMLInputElement>("input")!;
    input.type = "text";
    await change(input, "abc");
    expect(calls).toEqual([]);
    expect(row("editor.font_size").querySelector(".y-set-error")!.textContent).toMatch(/whole number/);
  });

  it("a stale file shows the banner and reloads", async () => {
    await nav("editor");
    snap.files[0]!.hash = H(50);
    await change(row("editor.font_size").querySelector("input")!, "19");
    const banner = host.querySelector<HTMLElement>(".y-settings-banner")!;
    expect(banner.hidden).toBe(false);
    expect(banner.textContent).toContain("changed outside");
  });

  it("search finds settings across sections and shows editable rows", async () => {
    const search = host.querySelector<HTMLInputElement>(".y-settings-search")!;
    search.value = "zotero";
    search.dispatchEvent(new Event("input"));
    expect(host.querySelector(".y-set-results")).not.toBeNull();
    expect(row("zotero.url")).not.toBeNull();
    expect(host.querySelector(".y-settings-navitem.y-active")).toBeNull();
    search.value = "statuses";
    search.dispatchEvent(new Event("input"));
    host.querySelector<HTMLElement>(".y-set-resultlink")!.click();
    await flush();
    expect(host.querySelector(".y-status-table")).not.toBeNull();
    expect(search.value).toBe("");
  });

  it("vault settings are disabled while the file has a problem", async () => {
    snap.files[2]!.problem = "syntax error: x";
    view.dispose();
    await mount();
    await nav("tasks");
    expect(row("todo.dir").querySelector("input")!.disabled).toBe(true);
  });
});

describe("Keybindings section", () => {
  beforeEach(async () => {
    commands.register("view.toggle.sidebar", { id: "view.toggle.sidebar", title: "View: Toggle Sidebar", keybinding: "Ctrl+B", run: () => {} });
    commands.register("note.x", { id: "note.x", title: "Note: Something", run: () => {} });
    await nav("keybindings");
  });
  const rowOf = (id: string): HTMLElement => host.querySelector<HTMLElement>(`.y-keys-row[data-command="${id}"]`)!;
  const press = (key: string, mods: { ctrlKey?: boolean; shiftKey?: boolean; altKey?: boolean }): void => {
    handleKey(new KeyboardEvent("keydown", { key, ...mods, cancelable: true }));
  };

  it("shows every command with its effective key and source", () => {
    expect(rowOf("view.toggle.sidebar").querySelector(".y-kbd")!.textContent).toBe("Ctrl+B");
    expect(rowOf("view.toggle.sidebar").textContent).toContain("Default");
    expect(rowOf("note.x").textContent).toContain("unbound");
  });

  it("recording a new key writes a [[bind]] edit and the key works afterwards", async () => {
    rowOf("note.x").querySelector<HTMLElement>(".y-keys-record")!.click();
    expect(rowOf("note.x").textContent).toContain("Press the new key");
    press("Control", { ctrlKey: true });
    expect(calls).toEqual([]);
    press("y", { ctrlKey: true, shiftKey: true });
    await flush();
    expect(calls).toEqual([{ file: "keymap", expect: H(2), edits: [{ type: "setBinds", binds: [{ key: "Ctrl+Shift+Y", command: "note.x" }] }] }]);
    expect(keyTable().get("Ctrl+Shift+Y")).toBe("note.x");
    expect(rowOf("note.x").querySelector(".y-kbd")!.textContent).toBe("Ctrl+Shift+Y");
    expect(rowOf("note.x").textContent).toContain("User");
  });

  it("a key in use asks first, naming the other command; Use anyway assigns it", async () => {
    rowOf("note.x").querySelector<HTMLElement>(".y-keys-record")!.click();
    press("b", { ctrlKey: true });
    await flush();
    const note = rowOf("note.x").querySelector<HTMLElement>(".y-keys-note")!;
    expect(note.textContent).toContain('Ctrl+B is already used by "View: Toggle Sidebar"');
    expect(calls).toEqual([]);
    note.querySelector<HTMLElement>(".y-keys-anyway")!.click();
    await flush();
    expect(calls[0]!.edits).toEqual([{ type: "setBinds", binds: [{ key: "Ctrl+B", command: "note.x" }] }]);
    expect(keyTable().get("Ctrl+B")).toBe("note.x");
  });

  it("Escape cancels, a key without Ctrl/Alt is refused", async () => {
    rowOf("note.x").querySelector<HTMLElement>(".y-keys-record")!.click();
    press("a", {});
    expect(rowOf("note.x").querySelector(".y-keys-note")!.textContent).toMatch(/Ctrl or Alt/);
    press("Escape", {});
    expect(rowOf("note.x").textContent).toContain("unbound");
    expect(calls).toEqual([]);
    // Capture is off again: a normal key reaches the key table.
    let ran = 0;
    commands.register("z", { id: "z", title: "Z", keybinding: "Ctrl+Alt+Z", run: () => void ran++ });
    press("z", { ctrlKey: true, altKey: true });
    expect(ran).toBe(1);
  });

  it("Reset and Remove edit the bind list; modified-only filters", async () => {
    snap.binds = [{ key: "Ctrl+Shift+Y", command: "note.x" }];
    setKeymap(snap.binds);
    view.dispose();
    await mount();
    await nav("keybindings");
    expect(host.querySelector(".y-keys-count")!.textContent).toBe("2 commands");
    const mod = host.querySelector<HTMLInputElement>(".y-keys-mod input")!;
    mod.checked = true;
    mod.dispatchEvent(new Event("change"));
    expect(host.querySelectorAll(".y-keys-row")).toHaveLength(1);
    rowOf("note.x").querySelector<HTMLElement>(".y-keys-reset")!.click();
    await flush();
    expect(calls.at(-1)!.edits).toEqual([{ type: "setBinds", binds: [] }]);
    mod.checked = false;
    mod.dispatchEvent(new Event("change"));
    rowOf("view.toggle.sidebar").querySelector<HTMLElement>(".y-keys-remove")!.click();
    await flush();
    expect(calls.at(-1)!.edits).toEqual([{ type: "setBinds", binds: [{ key: "Ctrl+B", command: "" }] }]);
    expect(keyTable().has("Ctrl+B")).toBe(false);
  });

  it("flags global commands", async () => {
    commands.register("g", { id: "g", title: "G: Global", global: true, run: () => {} });
    view.dispose();
    await mount();
    await nav("keybindings");
    expect(rowOf("g").querySelector(".y-keys-global")).not.toBeNull();
    expect(rowOf("note.x").querySelector(".y-keys-global")).toBeNull();
  });
});

describe("Tasks section", () => {
  beforeEach(async () => {
    await nav("tasks");
  });
  const rows = (): HTMLElement[] => [...host.querySelectorAll<HTMLElement>(".y-status-row")];
  const sent = (): TodoStatus[] => {
    const e = calls.at(-1)!.edits[0]!;
    if (e.type !== "setStatuses") throw new Error("not a status write");
    return e.statuses;
  };

  it("shows the statuses and writes the whole list to .notes.toml when a field changes", async () => {
    expect(rows()).toHaveLength(2);
    const name = rows()[0]!.querySelector<HTMLInputElement>(".y-status-nameinput")!;
    expect(name.value).toBe("open");
    await change(name, "todo");
    expect(calls[0]!.file).toBe("notes");
    expect(calls[0]!.expect).toBe(H(3));
    expect(sent()).toEqual([st("todo", "open", "gray", "o"), st("done", "done", "green", "d")]);
    await change(rows()[1]!.querySelector<HTMLSelectElement>(".y-status-catselect")!, "active");
    expect(sent()[1]!.category).toBe("active");
    rows()[0]!.querySelector<HTMLElement>('.y-status-swatch[data-color="blue"]')!.click();
    await flush();
    expect(sent()[0]!.color).toBe("blue");
    expect(rows()[0]!.querySelector('.y-status-swatch[data-color="blue"]')!.getAttribute("aria-checked")).toBe("true");
    await change(rows()[0]!.querySelector<HTMLInputElement>(".y-status-keyinput")!, "t");
    expect(sent()[0]!.key).toBe("t");
  });

  it("the colour picker offers the eight task roles through CSS variables", () => {
    const sw = [...rows()[0]!.querySelectorAll<HTMLElement>(".y-status-swatch")];
    expect(sw.map((s) => s.dataset.color)).toEqual(["red", "orange", "yellow", "green", "teal", "blue", "purple", "gray"]);
    expect(sw[0]!.style.getPropertyValue("--swatch")).toBe("var(--y-task-red)");
  });

  it("add, move and remove rewrite the list", async () => {
    host.querySelector<HTMLElement>(".y-status-add")!.click();
    await flush();
    expect(sent().map((s) => s.name)).toEqual(["open", "done", "status-3"]);
    expect(rows()).toHaveLength(3);
    rows()[2]!.querySelector<HTMLElement>(".y-status-up")!.click();
    await flush();
    expect(sent().map((s) => s.name)).toEqual(["open", "status-3", "done"]);
    rows()[1]!.querySelector<HTMLElement>(".y-status-remove")!.click();
    await flush();
    expect(sent().map((s) => s.name)).toEqual(["open", "done"]);
    expect(rows()[0]!.querySelector<HTMLElement>(".y-status-up")!.hasAttribute("disabled")).toBe(true);
  });

  it("per-field errors from the core appear in the row and the draft stays", async () => {
    refuse = [
      { key: "todo.status[0].name", message: "is used twice" },
      { key: "todo.status", message: "needs at least one status of category done" },
    ];
    const name = rows()[0]!.querySelector<HTMLInputElement>(".y-status-nameinput")!;
    await change(name, "done");
    const e = rows()[0]!.querySelector<HTMLElement>(".y-status-name .y-set-error")!;
    expect(e.hidden).toBe(false);
    expect(e.textContent).toBe("is used twice");
    expect(host.querySelector(".y-status-error")!.textContent).toContain("category done");
    expect(name.value).toBe("done");
    expect(snap.statuses[0]!.name).toBe("open");
    refuse = null;
    await change(name, "todo");
    expect(e.hidden).toBe(true);
    expect(host.querySelector<HTMLElement>(".y-status-error")!.hidden).toBe(true);
    expect(snap.statuses[0]!.name).toBe("todo");
  });

  it("restoring the defaults sends an empty list", async () => {
    await change(rows()[0]!.querySelector<HTMLInputElement>(".y-status-nameinput")!, "todo");
    const restore = host.querySelector<HTMLElement>(".y-status-restore")!;
    expect(restore.hidden).toBe(false);
    restore.click();
    await flush();
    expect(calls.at(-1)!.edits).toEqual([{ type: "setStatuses", statuses: [] }]);
  });
});

describe("Advanced section", () => {
  it("opens each settings file as text", async () => {
    const { openTextFile } = await import("../src/views/textfile");
    await nav("advanced");
    for (const f of ["config", "keymap", "notes", "userCss"]) host.querySelector<HTMLElement>(`.y-adv-open[data-file="${f}"]`)!.click();
    expect((openTextFile as ReturnType<typeof vi.fn>).mock.calls.map((c) => c[0])).toEqual(["config", "keymap", "notes", "userCss"]);
  });
});
