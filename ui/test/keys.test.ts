import { describe, expect, it } from "vitest";
import { normalise } from "../src/shell/keys";

describe("keys", () => {
  it("normalises modifiers and letter case", () => {
    expect(normalise(new KeyboardEvent("keydown", { key: "b", ctrlKey: true, altKey: true }))).toBe("Ctrl+Alt+B");
    expect(normalise(new KeyboardEvent("keydown", { key: "p", ctrlKey: true, shiftKey: true }))).toBe("Ctrl+Shift+P");
    expect(normalise(new KeyboardEvent("keydown", { key: "Escape" }))).toBe("Escape");
  });
});
