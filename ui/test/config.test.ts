// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ConfigPayload } from "../src/gen";

const dispatchMock = vi.hoisted(() => vi.fn());
vi.mock("../src/ipc", () => ({ dispatch: dispatchMock, onCoreEvent: () => () => {} }));

import { applyConfig, applyCorners, applyEditorSettings, applyUserCss, loadConfig } from "../src/config";
import { applyTheme } from "../src/theme";
import { commands } from "../src/registry";
import { bindingFor, setKeymap } from "../src/shell/keys";
import { resetCommandOutput, handleCommandFinished, registerCommandOutputView, summarise, syncUserCommands } from "../src/commands/user-commands";

const payload = (over: Partial<ConfigPayload> = {}): ConfigPayload => ({
  editor: { fontSize: 16, lineWidthCh: 72 },
  theme: null,
  corners: "rounded",
  keymap: [],
  userCss: null,
  themes: [
    { id: "default", title: "Default", appearance: "dark", builtin: true, swatches: [] },
    { id: "mine", title: "Mine", appearance: "light", builtin: false, swatches: [] },
  ],
  commands: [],
  warnings: [],
  ...over,
});

const themeCmds = (): string[] => commands.all().map((c) => c.id).filter((i) => i.startsWith("theme.")).sort();
const userCmds = (): string[] => commands.all().map((c) => c.id).filter((i) => i.startsWith("user.")).sort();

beforeEach(() => {
  document.head.innerHTML = "";
  document.body.innerHTML = "";
  dispatchMock.mockReset();
  applyConfig(payload({ themes: [] }), { setTheme: () => {} });
  setKeymap([]);
});

describe("user css", () => {
  it("is replaced, not duplicated, and removed when empty", () => {
    applyUserCss("a{color:red}");
    applyUserCss("b{color:blue}");
    const els = document.querySelectorAll("style#y-user-css");
    expect(els.length).toBe(1);
    expect(els[0]?.textContent).toBe("b{color:blue}");
    applyUserCss(null);
    expect(document.getElementById("y-user-css")).toBeNull();
    applyUserCss("  \n");
    expect(document.getElementById("y-user-css")).toBeNull();
  });

  it("stays after the theme and settings styles whatever the update order", () => {
    applyUserCss("u{}");
    applyEditorSettings({ fontSize: 20, lineWidthCh: 90 });
    applyTheme([["--y-editor-bg", "#112233"]]);
    applyTheme([["--y-editor-bg", "#445566"]]);
    const order = [...document.head.querySelectorAll("style")].map((s) => s.id);
    expect(order).toEqual(["y-theme", "y-settings", "y-user-css"]);
    expect(document.getElementById("y-theme")?.textContent).toBe(":root{--y-editor-bg:#445566;}");
    expect(document.getElementById("y-settings")?.textContent).toBe(":root{--y-editor-font-size:20px;--y-editor-width:90ch;}");
  });
});

describe("theme commands", () => {
  it("are regenerated from the theme list", () => {
    const setTheme = vi.fn();
    applyConfig(payload(), { setTheme });
    expect(themeCmds()).toEqual(["theme.default", "theme.mine"]);
    expect(commands.get("theme.mine")?.title).toBe("Theme: Mine");
    void commands.get("theme.mine")?.run();
    expect(setTheme).toHaveBeenCalledWith("mine");
    applyConfig(payload({ themes: [{ id: "other", title: "Other", appearance: "dark", builtin: false, swatches: [] }] }), { setTheme });
    expect(themeCmds()).toEqual(["theme.other"]);
  });
});

describe("user commands and keymap in a config", () => {
  it("registers Run: commands with their key and honours keymap overrides", () => {
    const cmds = [
      { name: "Count", key: "Ctrl+Alt+W", output: "notify" as const },
      { name: "Other", key: null, output: "buffer" as const },
    ];
    applyConfig(payload({ commands: cmds }), { setTheme: () => {} });
    expect(userCmds()).toEqual(["user.Count", "user.Other"]);
    expect(commands.get("user.Count")?.title).toBe("Run: Count");
    expect(bindingFor("user.Count")).toBe("Ctrl+Alt+W");
    applyConfig(payload({ commands: cmds, keymap: [{ key: "Ctrl+Alt+X", command: "user.Count" }] }), { setTheme: () => {} });
    expect(bindingFor("user.Count")).toBe("Ctrl+Alt+X");
    applyConfig(payload({ commands: [cmds[1]!] }), { setTheme: () => {} });
    expect(userCmds()).toEqual(["user.Other"]);
  });

  it("runs with the active file and selection", async () => {
    dispatchMock.mockResolvedValue({ type: "ok" });
    syncUserCommands([{ name: "X", key: null, output: "notify" }], { activeFile: () => "a/b.md", selection: () => "sel 'q'" });
    await commands.get("user.X")?.run();
    expect(dispatchMock).toHaveBeenCalledWith({
      type: "runUserCommand",
      data: { name: "X", file: "a/b.md", selection: "sel 'q'" },
    });
  });
});

describe("command output routing", () => {
  const toasts = (): string[] => [...document.querySelectorAll(".y-toast")].map((e) => e.textContent ?? "");

  it("notify mode and short output are toasts", () => {
    handleCommandFinished({ name: "wc", status: 0, output: "12 words\n", outputMode: "notify" });
    handleCommandFinished({ name: "b", status: 0, output: "short", outputMode: "buffer" });
    expect(toasts()).toEqual(["wc: 12 words", "b: short"]);
  });

  it("long buffer output goes to the panel, newest run replaces the content", async () => {
    registerCommandOutputView();
    const { views } = await import("../src/registry");
    const view = views.get("command-output")!({});
    const host = document.body.appendChild(document.createElement("div"));
    view.mount(host, {});
    expect(host.textContent).toContain("No command has run yet");
    // The panel itself needs the dock; without one only the content is updated.
    handleCommandFinished({ name: "one", status: 0, output: "x".repeat(400), outputMode: "buffer" });
    expect(toasts()).toEqual([]);
    expect(host.querySelector("pre")?.textContent).toBe("x".repeat(400));
    handleCommandFinished({ name: "two", status: 2, output: "y".repeat(500), outputMode: "buffer" });
    expect(host.querySelectorAll("pre").length).toBe(1);
    expect(host.querySelector("pre")?.textContent).toBe("y".repeat(500));
    expect(host.textContent).toContain("two failed (exit 2)");
    view.dispose();
    resetCommandOutput();
  });

  it("summarises failures and long output", () => {
    expect(summarise({ name: "n", status: null, output: "[killed after 1.0 s]" })).toBe("n failed: [killed after 1.0 s]");
    expect(summarise({ name: "n", status: 0, output: "" })).toBe("n: done");
    expect(summarise({ name: "n", status: 1, output: "" })).toBe("n failed (exit 1): no output");
    expect(summarise({ name: "n", status: 0, output: "1\n2\n3\n4\n" })).toBe("n: 1 | 2 | 3 …");
  });
});

describe("loadConfig", () => {
  it("applies the reply and toasts warnings", async () => {
    dispatchMock.mockResolvedValue({
      type: "config",
      data: { config: payload({ userCss: "p{}", warnings: ["config.toml:3:1: bad"] }) },
    });
    await loadConfig({ setTheme: () => {} });
    expect(document.getElementById("y-user-css")?.textContent).toBe("p{}");
    expect(document.querySelector(".y-toast-error .y-toast-text")?.textContent).toMatch(/^Config: config\.toml:3:1: bad\. Fix the file/);
  });
});

describe("corners", () => {
  it("sets and clears data-corners on the root element with the config", () => {
    applyConfig(payload({ corners: "square" }), { setTheme: () => {} });
    expect(document.documentElement.dataset.corners).toBe("square");
    applyConfig(payload({ corners: "rounded" }), { setTheme: () => {} });
    expect(document.documentElement.dataset.corners).toBeUndefined();
    applyCorners("square");
    applyCorners("bogus");
    expect(document.documentElement.hasAttribute("data-corners")).toBe(false);
  });
});
