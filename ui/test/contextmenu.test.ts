// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { closeContextMenu, isMenuKey, openContextMenu } from "../src/shell/contextmenu";

const key = (el: Element, k: string, init: KeyboardEventInit = {}) => el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, ...init }));
const menu = () => document.querySelector<HTMLElement>('[role="menu"]');
const items = () => [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')];

let opener: HTMLButtonElement;
beforeEach(() => {
  closeContextMenu();
  document.body.innerHTML = '<button id="o">o</button>';
  opener = document.getElementById("o") as HTMLButtonElement;
  opener.focus();
});

describe("context menu", () => {
  it("has menu/menuitem roles, focuses the first enabled item", () => {
    openContextMenu([{ id: "a", label: "A", disabled: true }, { id: "b", label: "B" }], { x: 5, y: 5 });
    expect(menu()).not.toBeNull();
    expect(items().map((i) => i.textContent)).toEqual(["A", "B"]);
    expect(items()[0]!.getAttribute("aria-disabled")).toBe("true");
    expect(document.activeElement).toBe(items()[1]);
  });

  it("arrows wrap and skip disabled items; Home/End", () => {
    openContextMenu([{ id: "a", label: "A" }, { id: "b", label: "B", disabled: true }, { id: "c", label: "C" }], { x: 0, y: 0 });
    const m = menu()!;
    expect(document.activeElement).toBe(items()[0]);
    key(m, "ArrowDown");
    expect(document.activeElement).toBe(items()[2]);
    key(m, "ArrowDown");
    expect(document.activeElement).toBe(items()[0]);
    key(m, "ArrowUp");
    expect(document.activeElement).toBe(items()[2]);
    key(m, "Home");
    expect(document.activeElement).toBe(items()[0]);
    key(m, "End");
    expect(document.activeElement).toBe(items()[2]);
  });

  it("Enter picks, closes and runs; disabled items do not run", () => {
    const a = vi.fn();
    const b = vi.fn();
    openContextMenu([{ id: "a", label: "A", run: a }, { id: "b", label: "B", disabled: true, run: b }], { x: 0, y: 0 });
    items()[1]!.click();
    expect(b).not.toHaveBeenCalled();
    expect(menu()).not.toBeNull();
    key(menu()!, "Enter");
    expect(a).toHaveBeenCalledOnce();
    expect(menu()).toBeNull();
    expect(document.activeElement).toBe(opener);
  });

  it("Escape closes and returns focus", () => {
    openContextMenu([{ id: "a", label: "A" }], { x: 0, y: 0 });
    key(menu()!, "Escape");
    expect(menu()).toBeNull();
    expect(document.activeElement).toBe(opener);
  });

  it("outside mousedown closes; only one menu at a time", () => {
    openContextMenu([{ id: "a", label: "A" }], { x: 0, y: 0 });
    openContextMenu([{ id: "b", label: "B" }], { x: 0, y: 0 });
    expect(document.querySelectorAll('[role="menu"]').length).toBe(1);
    document.body.dispatchEvent(new MouseEvent("mousedown", { bubbles: true }));
    expect(menu()).toBeNull();
  });

  it("recognises the keyboard triggers", () => {
    expect(isMenuKey(new KeyboardEvent("keydown", { key: "ContextMenu" }))).toBe(true);
    expect(isMenuKey(new KeyboardEvent("keydown", { key: "F10", shiftKey: true }))).toBe(true);
    expect(isMenuKey(new KeyboardEvent("keydown", { key: "F10" }))).toBe(false);
  });
});
