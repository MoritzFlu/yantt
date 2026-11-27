import { describe, expect, it } from "vitest";
import { parse, serialise } from "../src/shell/persist";

const hidden = { left: false, right: true, bottom: true };

describe("persist", () => {
  it("round trips", () => {
    const dv = { grid: [1, 2] };
    expect(parse(serialise(dv, hidden))).toEqual({ version: 1, dockview: dv, hidden });
  });
  it("rejects null, bad JSON, wrong version, missing hidden", () => {
    expect(parse(null)).toBeNull();
    expect(parse("{nope")).toBeNull();
    expect(parse(JSON.stringify({ version: 2, dockview: {}, hidden }))).toBeNull();
    expect(parse(JSON.stringify({ version: 1, dockview: {} }))).toBeNull();
    expect(parse(JSON.stringify({ version: 1, dockview: {}, hidden: { left: true } }))).toBeNull();
    expect(parse("42")).toBeNull();
  });
});

import { afterEach, beforeEach, vi } from "vitest";
import { STORAGE_KEY, createLayoutSaver, loadCurrent, type LayoutBackend } from "../src/shell/persist";

const stored = { version: 1 as const, dockview: { grid: 1 }, hidden };

function fakeBackend(current: unknown = null, fail = false) {
  const saves: [string | null, unknown][] = [];
  const be: LayoutBackend = {
    get: async () => {
      if (fail) throw new Error("no backend");
      return { current, names: [] };
    },
    save: async (n, l) => {
      if (fail) throw new Error("no backend");
      saves.push([n, l]);
    },
    load: async () => null,
    remove: async () => {},
  };
  return { be, saves };
}

function fakeStore(init: Record<string, string> = {}) {
  const m = new Map(Object.entries(init));
  return {
    m,
    getItem: (k: string) => m.get(k) ?? null,
    setItem: (k: string, v: string) => void m.set(k, v),
    removeItem: (k: string) => void m.delete(k),
  };
}

describe("loadCurrent", () => {
  it("prefers the core and leaves localStorage alone", async () => {
    const { be, saves } = fakeBackend(stored);
    const st = fakeStore({ [STORAGE_KEY]: JSON.stringify({ ...stored, dockview: "old" }) });
    expect((await loadCurrent(be, st)).stored).toEqual(stored);
    expect(saves).toEqual([]);
    expect(st.m.has(STORAGE_KEY)).toBe(true);
  });
  it("migrates localStorage to the core once and removes the key", async () => {
    const { be, saves } = fakeBackend(null);
    const st = fakeStore({ [STORAGE_KEY]: serialise(stored.dockview, hidden) });
    const r = await loadCurrent(be, st);
    expect(r).toEqual({ stored, hadData: true });
    expect(saves).toEqual([[null, stored]]);
    expect(st.m.has(STORAGE_KEY)).toBe(false);
  });
  it("keeps the key when the core refuses the migration", async () => {
    const { be } = fakeBackend(null);
    be.save = async () => {
      throw new Error("no vault");
    };
    const st = fakeStore({ [STORAGE_KEY]: serialise(stored.dockview, hidden) });
    expect((await loadCurrent(be, st)).stored).toEqual(stored);
    expect(st.m.has(STORAGE_KEY)).toBe(true);
  });
  it("falls back to localStorage without a core", async () => {
    const { be, saves } = fakeBackend(null, true);
    const st = fakeStore({ [STORAGE_KEY]: serialise(stored.dockview, hidden) });
    expect((await loadCurrent(be, st)).stored).toEqual(stored);
    expect(saves).toEqual([]);
    expect(st.m.has(STORAGE_KEY)).toBe(true);
  });
  it("reports nothing stored", async () => {
    expect(await loadCurrent(fakeBackend().be, fakeStore())).toEqual({ stored: null, hadData: false });
  });
});

describe("loadCurrent with a failed-save fallback", () => {
  const local = (ts: number) => JSON.stringify({ ts, layout: { ...stored, dockview: "local", savedAt: ts } });
  it("uses a newer local layout, pushes it to the core and deletes it", async () => {
    const { be, saves } = fakeBackend({ ...stored, dockview: "core", savedAt: 100 });
    const st = fakeStore({ [STORAGE_KEY]: local(200) });
    const r = await loadCurrent(be, st);
    expect(r.stored?.dockview).toBe("local");
    expect(saves.length).toBe(1);
    expect(st.m.has(STORAGE_KEY)).toBe(false);
  });
  it("ignores an older local layout", async () => {
    const { be, saves } = fakeBackend({ ...stored, dockview: "core", savedAt: 300 });
    const st = fakeStore({ [STORAGE_KEY]: local(200) });
    expect((await loadCurrent(be, st)).stored?.dockview).toBe("core");
    expect(saves).toEqual([]);
  });
});

describe("layout saver", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());
  it("debounces to one save with the last snapshot", async () => {
    const { be, saves } = fakeBackend();
    const s = createLayoutSaver(be, fakeStore(), 500);
    s.schedule(() => ({ ...stored, dockview: 1 }));
    await vi.advanceTimersByTimeAsync(300);
    s.schedule(() => ({ ...stored, dockview: 2 }));
    await vi.advanceTimersByTimeAsync(300);
    expect(saves).toEqual([]);
    await vi.advanceTimersByTimeAsync(300);
    expect(saves).toEqual([[null, { ...stored, dockview: 2, savedAt: expect.any(Number) }]]);
  });
  it("falls back to localStorage when the core fails", async () => {
    const { be } = fakeBackend(null, true);
    const st = fakeStore();
    createLayoutSaver(be, st, 10).schedule(() => stored);
    await vi.advanceTimersByTimeAsync(20);
    const kept = JSON.parse(st.m.get(STORAGE_KEY)!);
    expect(kept).toEqual({ ts: expect.any(Number), layout: { ...stored, savedAt: kept.ts } });
  });
});
