import { describe, expect, it } from "vitest";
import { isMainPanel, panelsToClose } from "../src/shell/tabmenu";

const tabs = ["editor:a", "textfile:b", "settings", "welcome", "editor:c", "command-output"];

describe("tab menu", () => {
  it("knows the main-area panels", () => {
    expect(["editor:x", "textfile:y", "settings", "command-output"].every(isMainPanel)).toBe(true);
    expect(["explorer", "git", "terminal", "welcome"].some(isMainPanel)).toBe(false);
  });
  it("closes the others, never the target or a non-main tab", () => {
    expect(panelsToClose(tabs, "settings", "others")).toEqual(["editor:a", "textfile:b", "editor:c", "command-output"]);
  });
  it("closes the tabs to the right", () => {
    expect(panelsToClose(tabs, "textfile:b", "right")).toEqual(["settings", "editor:c", "command-output"]);
    expect(panelsToClose(tabs, "command-output", "right")).toEqual([]);
  });
  it("closes all main tabs", () => {
    expect(panelsToClose(tabs, "editor:a", "all")).toEqual(["editor:a", "textfile:b", "settings", "editor:c", "command-output"]);
  });
  it("an unknown target closes nothing to the right", () => {
    expect(panelsToClose(tabs, "nope", "right")).toEqual([]);
  });
});
