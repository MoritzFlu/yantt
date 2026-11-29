// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../src/registry";
import { handleKey, inTerminal, setKeymap, terminalKeyPolicy } from "../src/shell/keys";
import { terminalKeyHandler } from "../src/terminal/keyhandler";

const key = (k: string, mods: Partial<KeyboardEventInit> = {}, type = "keydown") =>
  new KeyboardEvent(type, { key: k, bubbles: true, cancelable: true, ...mods });

const ids: string[] = [];
function bind(id: string, keybinding: string, run: () => void, global?: boolean): void {
  commands.register(id, { id, title: id, keybinding, run, ...(global ? { global } : {}) });
  ids.push(id);
}

beforeEach(() => setKeymap([]));
afterEach(() => {
  for (const id of ids.splice(0)) commands.unregister(id);
  document.body.innerHTML = "";
});

describe("D49 terminal key policy", () => {
  it("readline Alt chords go to the terminal", () => {
    for (const k of ["b", "f", "d", "."]) expect(terminalKeyPolicy(key(k, { altKey: true }))).toBe("terminal");
    const h = terminalKeyHandler(() => "", () => undefined);
    for (const k of ["b", "f", "d", "."]) expect(h(key(k, { altKey: true }))).toBe(true);
  });

  it("an app command bound to Alt+B does not fire while a terminal has the focus", () => {
    const run = vi.fn();
    bind("t.altb", "Alt+B", run);
    const term = document.body.appendChild(document.createElement("div"));
    term.className = "y-term";
    const ta = term.appendChild(document.createElement("textarea"));
    expect(inTerminal(ta)).toBe(true);
    expect(handleKey(Object.defineProperty(key("b", { altKey: true }), "target", { value: ta }))).toBe(false);
    expect(run).not.toHaveBeenCalled();
    // Outside a terminal it still works.
    expect(handleKey(Object.defineProperty(key("b", { altKey: true }), "target", { value: document.body }))).toBe(true);
    expect(run).toHaveBeenCalledTimes(1);
  });

  it("ordinary app keys (Ctrl+B, Ctrl+J, Ctrl+K) are the terminal's", () => {
    bind("t.b", "Ctrl+B", () => undefined);
    for (const k of ["b", "j", "k", "w", "a", "e", "u"]) expect(terminalKeyPolicy(key(k, { ctrlKey: true }))).toBe("terminal");
  });

  it("Ctrl+Shift chords and global commands belong to the app", () => {
    bind("t.pal", "Ctrl+Shift+P", () => undefined, true);
    bind("t.qo", "Ctrl+P", () => undefined, true);
    expect(terminalKeyPolicy(key("P", { ctrlKey: true, shiftKey: true }))).toBe("app");
    expect(terminalKeyPolicy(key("p", { ctrlKey: true }))).toBe("app");
    expect(terminalKeyPolicy(key("X", { ctrlKey: true, shiftKey: true }))).toBe("app");
    const h = terminalKeyHandler(() => "", () => undefined);
    expect(h(key("P", { ctrlKey: true, shiftKey: true }))).toBe(false);
    expect(h(key("p", { ctrlKey: true }))).toBe(false);
    expect(h(key("l", { ctrlKey: true }))).toBe(true);
  });

  it("a rebound global command keeps its global key, the old key is the terminal's again", () => {
    bind("t.qo", "Ctrl+P", () => undefined, true);
    setKeymap([{ key: "Ctrl+O", command: "t.qo" }]);
    expect(terminalKeyPolicy(key("o", { ctrlKey: true }))).toBe("app");
    expect(terminalKeyPolicy(key("p", { ctrlKey: true }))).toBe("terminal");
  });

  it("Ctrl+Shift+C copies the selection and is not sent to the shell", async () => {
    const write = vi.fn(async () => undefined);
    const h = terminalKeyHandler(() => "sel", () => undefined, write);
    const e = key("C", { ctrlKey: true, shiftKey: true });
    expect(h(e)).toBe(false);
    expect(write).toHaveBeenCalledWith("sel");
    expect(e.defaultPrevented).toBe(true);
    // Without a selection nothing is copied.
    const write2 = vi.fn(async () => undefined);
    expect(terminalKeyHandler(() => "", () => undefined, write2)(key("C", { ctrlKey: true, shiftKey: true }))).toBe(false);
    expect(write2).not.toHaveBeenCalled();
  });

  it("Ctrl+Shift+V is left to the browser's paste (xterm handles the paste event)", () => {
    const h = terminalKeyHandler(() => "", () => undefined);
    const e = key("V", { ctrlKey: true, shiftKey: true });
    expect(h(e)).toBe(false);
    expect(e.defaultPrevented).toBe(false);
  });
});
