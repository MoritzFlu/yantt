// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { mutedMessage } from "../src/shell/dom";
import { showModal } from "../src/shell/overlay";
import { toXtermTheme } from "../src/theme";

describe("shell helpers", () => {
  it("mutedMessage", () => {
    const e = mutedMessage("hi");
    expect(e.className).toBe("y-muted");
    expect(e.textContent).toBe("hi");
  });
  it("showModal runs actions and closes", () => {
    const run = vi.fn((close: () => void) => close());
    showModal({ title: "T", body: document.createElement("p"), actions: [{ label: "Go", primary: true, run }] });
    document.querySelector<HTMLButtonElement>(".y-modal-btn-primary")!.click();
    expect(run).toHaveBeenCalled();
    expect(document.querySelector(".y-modal-backdrop")).toBeNull();
  });
  it("toXtermTheme validates keys", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    expect(toXtermTheme({ foreground: "#fff" })).toBeNull();
    expect(warn).toHaveBeenCalled();
    const full = Object.fromEntries(
      "foreground background cursor selectionBackground black red green yellow blue magenta cyan white brightBlack brightRed brightGreen brightYellow brightBlue brightMagenta brightCyan brightWhite"
        .split(" ")
        .map((k) => [k, "#000"]),
    );
    expect(toXtermTheme(full)).not.toBeNull();
  });
});
