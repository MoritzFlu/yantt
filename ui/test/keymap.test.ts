// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { Registry, commands } from "../src/registry";
import { bindingFor, handleKey, keyTable, normaliseCombo, setKeymap } from "../src/shell/keys";

const ids = ["km.a", "km.b", "km.c"];

function setup(): { ran: string[] } {
  const ran: string[] = [];
  commands.register("km.a", { id: "km.a", title: "A", keybinding: "Ctrl+Alt+A", run: () => void ran.push("a") });
  commands.register("km.b", { id: "km.b", title: "B", keybinding: "Ctrl+B", run: () => void ran.push("b") });
  commands.register("km.c", { id: "km.c", title: "C", run: () => void ran.push("c") });
  return { ran };
}

afterEach(() => {
  setKeymap([]);
  for (const id of ids) commands.unregister(id);
});

const press = (key: string, o: KeyboardEventInit = {}): boolean =>
  handleKey(new KeyboardEvent("keydown", { key, ctrlKey: true, ...o }));

describe("Registry.unregister", () => {
  it("removes an item and reports whether it existed", () => {
    const r = new Registry<number>();
    r.register("a", 1);
    expect(r.unregister("a")).toBe(true);
    expect(r.unregister("a")).toBe(false);
    expect(r.has("a")).toBe(false);
    r.register("a", 2);
    expect(r.get("a")).toBe(2);
  });
});

describe("keymap overrides", () => {
  it("normalises user spellings", () => {
    expect(normaliseCombo("ctrl+alt+t")).toBe("Ctrl+Alt+T");
    expect(normaliseCombo("Shift+Ctrl+escape")).toBe("Ctrl+Shift+Escape");
    expect(normaliseCombo("Ctrl++")).toBe("Ctrl++");
  });

  it("uses default bindings without overrides", () => {
    setup();
    expect(bindingFor("km.b")).toBe("Ctrl+B");
    expect(bindingFor("km.c")).toBeUndefined();
  });

  it("rebinds a command: new key works, its default key is gone", () => {
    const { ran } = setup();
    setKeymap([{ key: "ctrl+alt+t", command: "km.b" }]);
    expect(bindingFor("km.b")).toBe("Ctrl+Alt+T");
    expect(press("b")).toBe(false);
    expect(press("t", { altKey: true })).toBe(true);
    expect(ran).toEqual(["b"]);
  });

  it("an empty command unbinds a key", () => {
    const { ran } = setup();
    setKeymap([{ key: "Ctrl+B", command: "" }]);
    expect(bindingFor("km.b")).toBeUndefined();
    expect(press("b")).toBe(false);
    expect(ran).toEqual([]);
  });

  it("binds a command that had no key, and a taken key moves to the new command", () => {
    const { ran } = setup();
    setKeymap([{ key: "Ctrl+Alt+A", command: "km.c" }]);
    expect(keyTable().get("Ctrl+Alt+A")).toBe("km.c");
    expect(bindingFor("km.a")).toBeUndefined();
    expect(press("a", { altKey: true })).toBe(true);
    expect(ran).toEqual(["c"]);
  });

  it("ignores a bind to an unknown command", () => {
    setup();
    setKeymap([{ key: "Ctrl+Q", command: "no.such" }]);
    expect(press("q")).toBe(false);
  });
});
