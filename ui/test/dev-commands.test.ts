// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { commands } from "../src/registry";
import { registerMetricsCommands, uniqueEntries } from "../src/metrics";
import { registerPasteImageCommand } from "../src/commands/paste-image";
import { showModal } from "../src/shell/overlay";

describe("dev-only commands (YANTT_DEV=1 builds only)", () => {
  it("are not registered in a release build (the test build has DEV off)", () => {
    registerMetricsCommands();
    registerPasteImageCommand(() => null);
    expect(commands.has("metrics.show")).toBe(false);
    expect(commands.has("image.paste")).toBe(false);
    expect(commands.has("view.toggle.search")).toBe(false);
  });
});

describe("metrics dialog", () => {
  it("lists each metric once (last value wins)", () => {
    expect(uniqueEntries([["a", 1], ["b", 2], ["a", 3]] as never)).toEqual([["a", 3], ["b", 2]]);
  });

  it("a dismissable modal closes on Escape and on a backdrop click; others stay", () => {
    const mk = (dismissable: boolean) => showModal({ title: "T", body: document.createElement("div"), actions: [], dismissable });
    mk(true);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(document.querySelector(".y-modal")).toBeNull();
    mk(true);
    document.querySelector(".y-modal-backdrop")!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(document.querySelector(".y-modal")).toBeNull();
    mk(false);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(document.querySelector(".y-modal")).not.toBeNull();
    document.body.innerHTML = "";
  });
});
