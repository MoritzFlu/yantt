// @vitest-environment jsdom
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { createDock, registerViews, type Dock } from "../src/shell/dock";
import { buildTopbar, segmentActive, type Topbar } from "../src/shell/topbar";
import { mountStatusPill } from "../src/shell/statusbar";
import { commands, views } from "../src/registry";
import { appState } from "../src/app-state";
import type { LayoutBackend } from "../src/shell/persist";

class RO { observe() {} unobserve() {} disconnect() {} }
(globalThis as { ResizeObserver?: unknown }).ResizeObserver ??= RO;

const backend: LayoutBackend = {
  get: async () => ({ current: null, names: [] }),
  save: async () => undefined,
  load: async () => null,
  remove: async () => undefined,
};
let dock: Dock;
let bar: Topbar;
let el: HTMLElement;
const seg = (id: string) => el.querySelector<HTMLButtonElement>(`[data-segment="${id}"]`)!;

beforeAll(() => {
  registerViews();
  for (const n of ["explorer", "outline", "backlinks"])
    views.register(n, () => ({ id: n, mount() {}, dispose() {}, state: () => null }));
});
beforeEach(async () => {
  document.body.innerHTML = "";
  const host = document.createElement("div");
  el = document.createElement("header");
  document.body.append(el, host);
  dock = createDock(host, () => bar?.refresh(), { backend, store: null });
  await dock.restore();
  bar = buildTopbar(el, dock);
});

describe("top bar segments", () => {
  it("follow panel presence and carry aria-pressed", () => {
    expect(seg("files").getAttribute("aria-pressed")).toBe("true");
    expect(seg("links").getAttribute("aria-pressed")).toBe("false");
    expect(seg("terminal").getAttribute("aria-pressed")).toBe("false");
    // closing the explorer from its tab updates the segment
    dock.api.getPanel("explorer")!.api.close();
    expect(seg("files").getAttribute("aria-pressed")).toBe("false");
  });

  it("Git segment shows the Git tab of the context bar, also when its panel was closed", () => {
    expect(seg("git").getAttribute("aria-pressed")).toBe("false");
    seg("git").click();
    expect(segmentActive(dock, "git")).toBe(true);
    expect(dock.api.getPanel("git")?.group).toBe(dock.api.getPanel("context")?.group);
    expect(seg("links").getAttribute("aria-pressed")).toBe("false");
    seg("git").click();
    expect(segmentActive(dock, "git")).toBe(false);
    dock.api.getPanel("git")!.api.close();
    seg("git").click();
    expect(dock.api.getPanel("git")?.group.api.isVisible).toBe(true);
    expect(seg("git").getAttribute("aria-pressed")).toBe("true");
  });

  it("toggle the panels, re-adding closed ones", () => {
    seg("files").click();
    expect(segmentActive(dock, "files")).toBe(false);
    expect(seg("files").classList.contains("active")).toBe(false);
    seg("files").click();
    expect(segmentActive(dock, "files")).toBe(true);
    dock.api.getPanel("terminal")!.api.close();
    seg("terminal").click();
    expect(dock.api.getPanel("terminal")?.group.api.isVisible).toBe(true);
    expect(seg("terminal").getAttribute("aria-pressed")).toBe("true");
  });

  it("Links and Context share the context bar and switch its tab", () => {
    seg("links").click();
    expect(segmentActive(dock, "links")).toBe(true);
    expect(segmentActive(dock, "context")).toBe(false);
    seg("context").click();
    expect(dock.isHidden("right")).toBe(false);
    expect(segmentActive(dock, "context")).toBe(true);
    expect(segmentActive(dock, "links")).toBe(false);
    seg("context").click();
    expect(dock.isHidden("right")).toBe(true);
    expect(seg("context").getAttribute("aria-pressed")).toBe("false");
  });

  it("are buttons (keyboard accessible) with labels", () => {
    for (const id of ["files", "links", "context", "terminal"]) {
      expect(seg(id).tagName).toBe("BUTTON");
      expect(seg(id).getAttribute("aria-label")).toBeTruthy();
    }
  });
});

describe("top bar actions", () => {
  it("vault switcher, search, theme and settings run their commands", () => {
    const run = vi.fn();
    for (const id of ["vault.open", "workbench.quickOpen", "theme.toggle", "preferences.settings"])
      commands.register(id, { id, title: id, run: () => run(id) });
    el.querySelector<HTMLElement>(".y-vault")!.click();
    el.querySelector<HTMLElement>(".y-search")!.click();
    el.querySelector<HTMLElement>(".y-theme-btn")!.click();
    el.querySelector<HTMLElement>(".y-settings-btn")!.click();
    expect(run.mock.calls.map((c) => c[0])).toEqual(["vault.open", "workbench.quickOpen", "theme.toggle", "preferences.settings"]);
  });

  it("shows the vault folder name and updates when it changes", () => {
    appState.vault = "/home/u/Notes";
    expect(el.querySelector(".y-vault-name")!.textContent).toBe("Notes");
    appState.vault = null;
    expect(el.querySelector(".y-vault-name")!.textContent).toBe("Open notes folder");
  });

  it("the theme button shows the icon of the theme it leads to", () => {
    bar.setAppearance("dark");
    const dark = el.querySelector(".y-theme-btn")!.innerHTML;
    bar.setAppearance("light");
    expect(el.querySelector(".y-theme-btn")!.innerHTML).not.toBe(dark);
  });
});

describe("status pill placement", () => {
  it("sits in the active editor group", () => {
    const pill = mountStatusPill(dock.api);
    const g = dock.api.getPanel("welcome")!.group;
    dock.api.getPanel("welcome")!.api.setActive();
    expect(pill.parentElement).toBe(g.element);
    expect(pill.classList.contains("y-status-pill")).toBe(true);
  });
});
