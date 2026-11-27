// @vitest-environment jsdom
import { beforeAll, beforeEach, describe, expect, it } from "vitest";
import { createDockview } from "dockview-core/dist/dockview-core.js";
import type { DockviewApi, IContentRenderer } from "dockview-core";
import { commands, runCommand } from "../src/registry";
import { setDockApi } from "../src/shell/api";
import { registerGroupCommands } from "../src/shell/editor-groups";
import { normalise } from "../src/shell/keys";

class RO { observe() {} unobserve() {} disconnect() {} }
(globalThis as { ResizeObserver?: unknown }).ResizeObserver ??= RO;

let api: DockviewApi;

beforeAll(() => registerGroupCommands());
beforeEach(() => {
  document.body.innerHTML = "";
  const el = document.createElement("div");
  document.body.appendChild(el);
  api = createDockview(el, {
    createComponent: (): IContentRenderer => ({
      element: document.createElement("div"),
      init() {},
    }),
  });
  setDockApi(api);
});

const add = (id: string, ref?: string) =>
  api.addPanel({ id, component: "x", title: id, position: ref ? { referencePanel: ref, direction: "within" } : undefined });
const sameGroup = (a: string, b: string) => api.getPanel(a)?.group === api.getPanel(b)?.group;

describe("keys", () => {
  it("normalises Ctrl+\\ and Ctrl+W", () => {
    expect(normalise(new KeyboardEvent("keydown", { key: "\\", ctrlKey: true }))).toBe("Ctrl+\\");
    expect(normalise(new KeyboardEvent("keydown", { key: "w", ctrlKey: true }))).toBe("Ctrl+W");
  });
  it("binds the commands", () => {
    expect(commands.get("view.editor.split")?.keybinding).toBe("Ctrl+\\");
    expect(commands.get("view.editor.close")?.keybinding).toBe("Ctrl+W");
  });
});

describe("group commands", () => {
  it("split moves the active editor to a new group", async () => {
    add("editor:a");
    add("editor:b", "editor:a");
    api.getPanel("editor:b")?.api.setActive();
    await runCommand("view.editor.split");
    expect(api.groups.length).toBe(2);
    expect(sameGroup("editor:a", "editor:b")).toBe(false);
  });
  it("split is a no-op for a lone editor", async () => {
    add("editor:a");
    await runCommand("view.editor.split");
    expect(api.groups.length).toBe(1);
  });
  for (const [id, dir] of [["moveLeft", "left"], ["moveRight", "right"], ["moveAbove", "top"], ["moveBelow", "bottom"]] as const) {
    it(`move ${dir} splits when there is no neighbour`, async () => {
      add("editor:a");
      add("editor:b", "editor:a");
      api.getPanel("editor:b")?.api.setActive();
      await runCommand(`view.editor.${id}`);
      expect(api.groups.length).toBe(2);
      expect(sameGroup("editor:a", "editor:b")).toBe(false);
    });
  }
  it("focus next/previous group cycles", async () => {
    add("editor:a");
    add("editor:b", "editor:a");
    api.getPanel("editor:b")?.api.setActive();
    await runCommand("view.editor.split");
    expect(api.activePanel?.id).toBe("editor:b");
    await runCommand("view.group.next");
    expect(api.activePanel?.id).toBe("editor:a");
    await runCommand("view.group.prev");
    expect(api.activePanel?.id).toBe("editor:b");
  });
  it("close editor closes the active editor panel only", async () => {
    add("editor:a");
    add("other");
    api.getPanel("other")?.api.setActive();
    await runCommand("view.editor.close");
    expect(api.getPanel("other")).toBeDefined();
    api.getPanel("editor:a")?.api.setActive();
    await runCommand("view.editor.close");
    expect(api.getPanel("editor:a")).toBeUndefined();
  });
});
