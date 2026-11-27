import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../src/registry";
import { openQuickInput, type Item } from "../src/shell/quickinput";
import { collectNotes, openPalette, openQuickOpen, resetRecentCommands } from "../src/commands/quickopen";
import { installKeybindings } from "../src/shell/keys";
import type { DirEntry } from "../src/gen";

const tick = () => new Promise((r) => setTimeout(r, 0));
const input = () => document.querySelector<HTMLInputElement>(".y-qi-input")!;
const rows = () => [...document.querySelectorAll<HTMLElement>(".y-qi-row")].map((r) => r.querySelector(".y-qi-label")!.textContent);
const key = (k: string) => input().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
const type = (v: string) => {
  input().value = v;
  input().dispatchEvent(new Event("input", { bubbles: true }));
};
const ITEMS: Item[] = [
  { id: "1", label: "alpha" },
  { id: "2", label: "beta" },
  { id: "3", label: "gamma" },
];

beforeEach(() => {
  document.body.innerHTML = "";
  for (const c of commands.all()) (commands as unknown as { items: Map<string, unknown> }).items.delete(c.id);
  resetRecentCommands();
});

describe("quick input", () => {
  it("lists items, filters, highlights, and sets aria", async () => {
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick: () => {} });
    await tick();
    expect(rows()).toEqual(["alpha", "beta", "gamma"]);
    expect(input().getAttribute("role")).toBe("combobox");
    expect(input().getAttribute("aria-activedescendant")).toBe(document.querySelector('[aria-selected="true"]')!.id);
    type("bt");
    expect(rows()).toEqual(["beta"]);
    expect(document.querySelector("mark.y-qi-match")!.textContent).toBe("b");
  });

  it("navigates with wrap and Enter picks", async () => {
    const onPick = vi.fn();
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick });
    await tick();
    key("ArrowUp");
    key("Enter");
    expect(onPick).toHaveBeenCalledWith(ITEMS[2]);
    expect(document.querySelector(".y-qi")).toBeNull();
  });

  it("ArrowDown wraps to the first row", async () => {
    const onPick = vi.fn();
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick });
    await tick();
    key("ArrowDown");
    key("ArrowDown");
    key("ArrowDown");
    key("Enter");
    expect(onPick).toHaveBeenCalledWith(ITEMS[0]);
  });

  it("Escape closes, click picks, outside click closes", async () => {
    const onPick = vi.fn();
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick });
    await tick();
    key("Escape");
    expect(document.querySelector(".y-qi")).toBeNull();
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick });
    await tick();
    document.querySelectorAll<HTMLElement>(".y-qi-row")[1]!.click();
    expect(onPick).toHaveBeenCalledWith(ITEMS[1]);
    openQuickInput({ placeholder: "p", items: () => ITEMS, onPick });
    document.querySelector(".y-qi-backdrop")!.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(document.querySelector(".y-qi")).toBeNull();
  });
});

describe("palette", () => {
  it("runs the picked command and lists recents first", async () => {
    const runs: string[] = [];
    for (const id of ["a", "b", "c"]) commands.register(id, { id, title: `Cmd ${id}`, run: () => void runs.push(id) });
    commands.register("hidden", { id: "hidden", title: "Hidden", when: () => false, run: () => {} });
    openPalette();
    await tick();
    expect(rows()).toEqual(["Cmd a", "Cmd b", "Cmd c"]);
    key("ArrowUp");
    key("Enter");
    await tick();
    expect(runs).toEqual(["c"]);
    openPalette();
    await tick();
    expect(rows()[0]).toBe("Cmd c");
  });

  it("caps recents at 5", async () => {
    for (let i = 0; i < 7; i++) commands.register(`c${i}`, { id: `c${i}`, title: `C${i}`, run: () => {} });
    for (let i = 0; i < 7; i++) {
      openPalette();
      await tick();
      type(`C${i}`);
      key("Enter");
      await tick();
    }
    openPalette();
    await tick();
    expect(rows().slice(0, 5)).toEqual(["C6", "C5", "C4", "C3", "C2"]);
    expect(rows().slice(5)).toEqual(["C0", "C1"]);
  });

  it("Ctrl+Shift+P opens it via the capture-phase key handler", async () => {
    const { registerQuickInputCommands } = await import("../src/commands/quickopen");
    registerQuickInputCommands({ list: async () => [], open: () => {} });
    const off = installKeybindings();
    const ta = document.createElement("div");
    document.body.append(ta);
    ta.addEventListener("keydown", (e) => e.stopPropagation());
    ta.dispatchEvent(new KeyboardEvent("keydown", { key: "P", ctrlKey: true, shiftKey: true, bubbles: true }));
    await tick();
    expect(input()).toBeTruthy();
    off();
  });
});

describe("quick open", () => {
  const e = (path: string, isDir = false): DirEntry => ({ path, name: path.split("/").pop()!, isDir });
  const FS: Record<string, DirEntry[]> = {
    "": [e("a", true), e("top.md"), e("img.png")],
    a: [e("a/b", true), e("a/mid.md")],
    "a/b": [e("a/b/deep.md")],
  };
  const deps = () => ({ list: vi.fn(async (d: string | null) => FS[d ?? ""] ?? []), open: vi.fn() });

  it("collects nested notes only", async () => {
    expect((await collectNotes(deps())).map((i) => i.id).sort()).toEqual(["a/b/deep.md", "a/mid.md", "top.md"]);
  });

  it("picks open the note; '>' switches to command mode", async () => {
    const d = deps();
    commands.register("x", { id: "x", title: "Do X", run: () => {} });
    openQuickOpen(d);
    await tick();
    expect(rows()).toContain("a/b/deep");
    type("deep");
    key("Enter");
    expect(d.open).toHaveBeenCalledWith("a/b/deep.md");
    openQuickOpen(d);
    await tick();
    type(">");
    await tick();
    expect(rows()).toEqual(["Do X"]);
    type(">do");
    expect(rows()).toEqual(["Do X"]);
    type("");
    await tick();
    expect(rows()).toContain("top");
  });
});
