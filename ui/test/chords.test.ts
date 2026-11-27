// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../src/registry";
import { CHORD_TIMEOUT_MS, disarmChord, handleKey, normaliseCombo, pendingChord, setKeymap } from "../src/shell/keys";

const ran: string[] = [];
const key = (k: string, o: KeyboardEventInit = {}): KeyboardEvent => new KeyboardEvent("keydown", { key: k, cancelable: true, ...o });

beforeEach(() => {
  vi.useFakeTimers();
  ran.length = 0;
  commands.register("ch.z", { id: "ch.z", title: "Z", keybinding: "Ctrl+K Z", run: () => void ran.push("z") });
  commands.register("ch.b", { id: "ch.b", title: "B", keybinding: "Ctrl+B", run: () => void ran.push("b") });
});
afterEach(() => {
  disarmChord();
  setKeymap([]);
  commands.unregister("ch.z");
  commands.unregister("ch.b");
  vi.useRealTimers();
});

describe("chords", () => {
  it("normalises chord spellings", () => {
    expect(normaliseCombo("ctrl+k z")).toBe("Ctrl+K Z");
    expect(normaliseCombo("Ctrl+K  ctrl+z")).toBe("Ctrl+K Ctrl+Z");
  });

  it("Ctrl+K arms, then Z runs the command", () => {
    const first = key("k", { ctrlKey: true });
    expect(handleKey(first)).toBe(true);
    expect(first.defaultPrevented).toBe(true);
    expect(pendingChord()).toBe("Ctrl+K");
    expect(ran).toEqual([]);
    expect(handleKey(key("z"))).toBe(true);
    expect(ran).toEqual(["z"]);
    expect(pendingChord()).toBeNull();
  });

  it("ignores modifier-only strokes while armed", () => {
    handleKey(key("k", { ctrlKey: true }));
    expect(handleKey(key("Control"))).toBe(false);
    expect(pendingChord()).toBe("Ctrl+K");
    handleKey(key("z"));
    expect(ran).toEqual(["z"]);
  });

  it("Escape disarms without running anything", () => {
    handleKey(key("k", { ctrlKey: true }));
    expect(handleKey(key("Escape"))).toBe(true);
    expect(pendingChord()).toBeNull();
    expect(handleKey(key("z"))).toBe(false);
    expect(ran).toEqual([]);
  });

  it("times out after 1.5 s", () => {
    handleKey(key("k", { ctrlKey: true }));
    vi.advanceTimersByTime(CHORD_TIMEOUT_MS - 1);
    expect(pendingChord()).toBe("Ctrl+K");
    vi.advanceTimersByTime(2);
    expect(pendingChord()).toBeNull();
    expect(handleKey(key("z"))).toBe(false);
    expect(ran).toEqual([]);
  });

  it("a non-matching second stroke disarms and passes through to the editor", () => {
    handleKey(key("k", { ctrlKey: true }));
    const x = key("x");
    expect(handleKey(x)).toBe(false);
    expect(x.defaultPrevented).toBe(false);
    expect(pendingChord()).toBeNull();
    expect(ran).toEqual([]);
  });

  it("a matching second stroke and Escape are prevented", () => {
    handleKey(key("k", { ctrlKey: true }));
    const z = key("z");
    handleKey(z);
    expect(z.defaultPrevented).toBe(true);
    handleKey(key("k", { ctrlKey: true }));
    const esc = key("Escape");
    expect(handleKey(esc)).toBe(true);
    expect(esc.defaultPrevented).toBe(true);
  });

  it("ignores IME composition events entirely (armed or not)", () => {
    const c1 = key("k", { ctrlKey: true, isComposing: true });
    expect(handleKey(c1)).toBe(false);
    expect(pendingChord()).toBeNull();
    handleKey(key("k", { ctrlKey: true }));
    expect(handleKey(key("z", { isComposing: true }))).toBe(false);
    expect(handleKey(key("Process", { keyCode: 229 }))).toBe(false);
    expect(pendingChord()).toBe("Ctrl+K");
    expect(ran).toEqual([]);
  });

  it("single-stroke bindings still work and need no chord", () => {
    expect(handleKey(key("b", { ctrlKey: true }))).toBe(true);
    expect(ran).toEqual(["b"]);
  });

  it("user overrides can bind chords", () => {
    setKeymap([{ key: "ctrl+k b", command: "ch.b" }]);
    handleKey(key("k", { ctrlKey: true }));
    handleKey(key("b"));
    expect(ran).toEqual(["b"]);
  });
});
