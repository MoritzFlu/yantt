// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { createNameField } from "../src/shell/namefield";
import { createNewNoteAction } from "../src/shell/newnote";

const key = (el: Element, k: string) => el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
const tick = () => new Promise((r) => setTimeout(r, 0));

describe("name field", () => {
  it("shows the error and stays open on failure, closes on success", async () => {
    const onClose = vi.fn();
    let err: string | null = "taken";
    const f = createNameField({ placeholder: "n", submit: async () => err, onClose });
    document.body.append(f.el);
    f.input.value = "x";
    key(f.input, "Enter");
    await tick();
    expect(f.error.hidden).toBe(false);
    expect(f.error.textContent).toBe("taken");
    expect(onClose).not.toHaveBeenCalled();
    err = null;
    key(f.input, "Enter");
    await tick();
    expect(onClose).toHaveBeenCalledWith(true);
  });
  it("Escape cancels", () => {
    const onClose = vi.fn();
    const f = createNameField({ placeholder: "n", submit: () => null, onClose });
    key(f.input, "Escape");
    expect(onClose).toHaveBeenCalledWith(false);
  });
});

describe("tab-bar action", () => {
  it("+ turns into a field and Esc restores the button", () => {
    const a = createNewNoteAction(() => true);
    document.body.append(a.element);
    const btn = a.element.querySelector<HTMLButtonElement>(".y-newnote-btn")!;
    btn.click();
    const input = a.element.querySelector<HTMLInputElement>("input")!;
    expect(input).not.toBeNull();
    key(input, "Escape");
    expect(a.element.querySelector(".y-newnote-btn")).not.toBeNull();
    expect(a.element.querySelector("input")).toBeNull();
  });
  it("is hidden when the group has no editors", () => {
    let v = false;
    const a = createNewNoteAction(() => v);
    expect(a.element.hidden).toBe(true);
    v = true;
    a.refresh();
    expect(a.element.hidden).toBe(false);
  });
});
