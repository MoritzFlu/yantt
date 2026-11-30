import { describe, expect, it } from "vitest";
import type { SettingDef } from "../src/gen";
import type { Command } from "../src/registry";
import {
  addStatus,
  assignBinding,
  filterRows,
  findConflict,
  keyRows,
  moveStatus,
  recordKey,
  removeBinding,
  removeStatus,
  resetBinding,
  rowErrors,
  searchSettings,
  sectionOf,
} from "../src/views/settings/model";

const def = (key: string, section: string, label: string, description: string): SettingDef => ({
  key,
  file: "config",
  section,
  label,
  description,
  kind: { type: "text" },
  default: null,
  restart: false,
});
const schema = [
  def("editor.font_size", "Editor", "Font size", "Font size of the editor text in px."),
  def("editor.line_width_ch", "Editor", "Line width", "Width of the text column in characters."),
  def("zotero.url", "Zotero", "Zotero URL", "Base URL of Zotero's local server."),
  def("plot.timeout_s", "Plots / Export", "Plot timeout (s)", "Seconds before a plot script is killed."),
];

describe("settings search", () => {
  it("finds settings across sections by label, help text or key", () => {
    expect(searchSettings("font", schema).map((h) => h.key)).toEqual(["editor.font_size"]);
    expect(searchSettings("column", schema).map((h) => h.key)).toEqual(["editor.line_width_ch"]);
    expect(searchSettings("zotero", schema)[0]).toMatchObject({ section: "zotero", key: "zotero.url" });
    expect(searchSettings("plot_timeout plot", schema)).toEqual([]);
    expect(searchSettings("   ", schema)).toEqual([]);
  });

  it("requires every word and ranks label matches first; static sections are found", () => {
    expect(searchSettings("editor px", schema).map((h) => h.key)).toEqual(["editor.font_size"]);
    const hits = searchSettings("key", schema);
    expect(hits.some((h) => h.section === "keybindings" && h.key === undefined)).toBe(true);
    expect(searchSettings("statuses", schema)[0]).toMatchObject({ section: "tasks" });
    expect(searchSettings("toml", schema).some((h) => h.section === "advanced")).toBe(true);
  });

  it("maps schema sections to nav sections", () => {
    expect(sectionOf({ section: "Plots / Export" })).toBe("plots");
    expect(sectionOf({ section: "Appearance" })).toBe("appearance");
    expect(sectionOf({ section: "Unknown" })).toBe("advanced");
  });
});

describe("recording a key", () => {
  const ev = (key: string, mods: Partial<Record<"ctrlKey" | "altKey" | "shiftKey" | "metaKey", boolean>> = {}) => ({
    key,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    ...mods,
  });

  it("builds the spelling of keymap.toml", () => {
    expect(recordKey(ev("y", { ctrlKey: true, shiftKey: true }))).toEqual({ kind: "combo", combo: "Ctrl+Shift+Y" });
    expect(recordKey(ev("t", { ctrlKey: true, altKey: true }))).toEqual({ kind: "combo", combo: "Ctrl+Alt+T" });
    expect(recordKey(ev("F8"))).toEqual({ kind: "combo", combo: "F8" });
    expect(recordKey(ev(",", { ctrlKey: true }))).toEqual({ kind: "combo", combo: "Ctrl+," });
  });

  it("ignores modifiers, cancels on Escape, refuses unmodified or Super keys", () => {
    expect(recordKey(ev("Control", { ctrlKey: true }))).toEqual({ kind: "ignore" });
    expect(recordKey(ev("Shift", { shiftKey: true }))).toEqual({ kind: "ignore" });
    expect(recordKey(ev("Escape"))).toEqual({ kind: "cancel" });
    expect(recordKey(ev("a"))).toMatchObject({ kind: "invalid" });
    expect(recordKey(ev("a", { shiftKey: true }))).toMatchObject({ kind: "invalid" });
    expect(recordKey(ev("a", { metaKey: true, ctrlKey: true }))).toMatchObject({ kind: "invalid" });
  });
});

describe("conflicts", () => {
  const table = new Map([
    ["Ctrl+B", "view.toggle.sidebar"],
    ["Ctrl+K Z", "focus.zen"],
  ]);
  it("names the other command", () => {
    expect(findConflict(table, "Ctrl+B", "x")).toBe("view.toggle.sidebar");
    expect(findConflict(table, "Ctrl+B", "view.toggle.sidebar")).toBeNull();
    expect(findConflict(table, "Ctrl+J", "x")).toBeNull();
  });
  it("a chord's first stroke conflicts too", () => {
    expect(findConflict(table, "Ctrl+K", "x")).toBe("focus.zen");
    expect(findConflict(table, "Ctrl+K", "focus.zen")).toBeNull();
  });
});

describe("keymap.toml edits", () => {
  it("assign replaces the command's binds and a user bind of the same key", () => {
    const binds = [
      { key: "Ctrl+Alt+T", command: "a" },
      { key: "ctrl+alt+y", command: "b" },
    ];
    expect(assignBinding(binds, "a", "Ctrl+Alt+Y")).toEqual([{ key: "Ctrl+Alt+Y", command: "a" }]);
    expect(assignBinding([], "a", "F8")).toEqual([{ key: "F8", command: "a" }]);
  });
  it("reset drops the binds and the explicit unbind of the default key", () => {
    const binds = [
      { key: "Ctrl+Alt+T", command: "a" },
      { key: "Ctrl+B", command: "" },
      { key: "Ctrl+Q", command: "c" },
    ];
    expect(resetBinding(binds, "a", null)).toEqual([binds[1], binds[2]]);
    expect(resetBinding(binds, "view.toggle.sidebar", "Ctrl+B")).toEqual([binds[0], binds[2]]);
  });
  it("remove unbinds the default key explicitly", () => {
    expect(removeBinding([{ key: "Ctrl+Alt+T", command: "a" }], "a", "Ctrl+B")).toEqual([{ key: "Ctrl+B", command: "" }]);
    expect(removeBinding([], "a", null)).toEqual([]);
  });
});

describe("key rows", () => {
  const cmds: Command[] = [
    { id: "view.toggle.sidebar", title: "View: Toggle Sidebar", keybinding: "Ctrl+B", run: () => {} },
    { id: "note.new", title: "Note: New Note", run: () => {}, global: true },
  ];
  const binds = [{ key: "Ctrl+Alt+N", command: "note.new" }];
  const eff = (id: string): string | undefined => (id === "view.toggle.sidebar" ? "Ctrl+B" : id === "note.new" ? "Ctrl+Alt+N" : undefined);
  it("shows the effective key, the source and the global flag", () => {
    const rows = keyRows(cmds, eff, binds);
    expect(rows.map((r) => r.id)).toEqual(["note.new", "view.toggle.sidebar"]);
    expect(rows[0]).toMatchObject({ key: "Ctrl+Alt+N", source: "user", modified: true, global: true });
    expect(rows[1]).toMatchObject({ key: "Ctrl+B", defaultKey: "Ctrl+B", source: "default", modified: false });
  });
  it("filters by title, id and key and by modified", () => {
    const rows = keyRows(cmds, eff, binds);
    expect(filterRows(rows, "sidebar", false).map((r) => r.id)).toEqual(["view.toggle.sidebar"]);
    expect(filterRows(rows, "ctrl+alt", false).map((r) => r.id)).toEqual(["note.new"]);
    expect(filterRows(rows, "note.new", false)).toHaveLength(1);
    expect(filterRows(rows, "", true).map((r) => r.id)).toEqual(["note.new"]);
  });
});

describe("status table helpers", () => {
  const list = [
    { name: "open", category: "open" as const, color: "gray", key: "o" },
    { name: "done", category: "done" as const, color: "green", key: "d" },
  ];
  it("adds with a free name, removes and reorders", () => {
    expect(addStatus(list).map((s) => s.name)).toEqual(["open", "done", "status-3"]);
    expect(addStatus([...list, { ...list[0]!, name: "status-3" }]).at(-1)!.name).toBe("status-4");
    expect(removeStatus(list, 0).map((s) => s.name)).toEqual(["done"]);
    expect(moveStatus(list, 1, -1).map((s) => s.name)).toEqual(["done", "open"]);
    expect(moveStatus(list, 0, -1).map((s) => s.name)).toEqual(["open", "done"]);
  });
  it("splits the core's field errors by row", () => {
    const errs = [
      { key: "todo.status[1].name", message: "is used twice" },
      { key: "todo.status[1].key", message: "must be one letter or digit" },
      { key: "todo.status", message: "needs a done status" },
    ];
    expect(rowErrors(errs, 1)).toEqual({ name: "is used twice", key: "must be one letter or digit" });
    expect(rowErrors(errs, 0)).toEqual({});
  });
});
