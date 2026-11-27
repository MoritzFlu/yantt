import { describe, expect, it, vi } from "vitest";
import { applyTheme, setXtermTheme, xtermTheme, type XtermTheme } from "../src/theme";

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
});
