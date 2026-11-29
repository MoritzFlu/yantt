import { describe, expect, it, vi } from "vitest";
import { applyTheme, defaultThemeId, isThemePicked, markThemePicked, pairedThemeId, setXtermTheme, xtermTheme, type XtermTheme } from "../src/theme";

describe("theme", () => {
  it("applies --y- vars and ignores others", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const el = document.createElement("div");
    applyTheme([["--y-editor-bg", "#123456"], ["color", "red"]], el);
    expect(el.style.getPropertyValue("--y-editor-bg")).toBe("#123456");
    expect(el.style.getPropertyValue("color")).toBe("");
    expect(warn).toHaveBeenCalledTimes(1);
    warn.mockRestore();
  });

  it("round-trips the xterm theme", () => {
    expect(xtermTheme()).toBeNull();
    const t = Object.fromEntries(
      ["foreground","background","cursor","selectionBackground","black","red","green","yellow","blue","magenta","cyan","white","brightBlack","brightRed","brightGreen","brightYellow","brightBlue","brightMagenta","brightCyan","brightWhite"].map((k) => [k, "#000"]),
    ) as unknown as XtermTheme;
    setXtermTheme(t);
    expect(xtermTheme()).toBe(t);
  });

  it("the default pair follows the system appearance until a theme is picked", () => {
    expect(defaultThemeId(true)).toBe("ink");
    expect(defaultThemeId(false)).toBe("paper");
    const mem = new Map<string, string>();
    const store = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) };
    expect(isThemePicked(store)).toBe(false);
    markThemePicked(store);
    expect(isThemePicked(store)).toBe(true);
  });

  it("the toggle switches within the current pair", () => {
    expect(pairedThemeId("paper", "light")).toBe("ink");
    expect(pairedThemeId("ink", "dark")).toBe("paper");
    expect(pairedThemeId("catppuccin-mocha", "dark")).toBe("catppuccin-latte");
    expect(pairedThemeId("catppuccin-latte", "light")).toBe("catppuccin-mocha");
    expect(pairedThemeId("mine", "light")).toBe("ink");
    expect(pairedThemeId("mine", "dark")).toBe("paper");
  });
});
