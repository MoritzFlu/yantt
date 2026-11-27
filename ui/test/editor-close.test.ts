// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let closeCb: ((e: { preventDefault(): void }) => unknown) | null = null;
const destroy = vi.fn(async () => {});
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    onCloseRequested: async (cb: typeof closeCb) => {
      closeCb = cb;
    },
    destroy,
  }),
}));

import { AutoSaver, type SaveTransport } from "../src/editor/autosave";
import { flushAll, installCloseFlush, trackSaver } from "../src/views/editor";

const never: SaveTransport = { save: () => new Promise(() => {}) };
const conflict: SaveTransport = { save: async () => ({ kind: "conflict", disk: "x", diskText: null }) };
const ok: SaveTransport = { save: async (_i, v) => ({ kind: "saved", version: v, hash: "h" }) };

let untrack: (() => void)[] = [];
function add(t: SaveTransport, path: string, edit = true): AutoSaver {
  const s = new AutoSaver(1, t, () => "text", { idleMs: 100000 });
  if (edit) s.edited();
  untrack.push(trackSaver(s, path));
  return s;
}
const request = (): Promise<unknown> | unknown => closeCb!({ preventDefault: () => {} });
const flushTimers = async (): Promise<void> => {
  await vi.advanceTimersByTimeAsync(10);
};
const btn = (label: string): HTMLButtonElement =>
  [...document.querySelectorAll<HTMLButtonElement>(".y-modal-btn")].find((b) => b.textContent === label)!;

beforeEach(async () => {
  vi.useFakeTimers();
  document.body.innerHTML = "";
  destroy.mockClear();
  await installCloseFlush();
});
afterEach(() => {
  untrack.forEach((u) => u());
  untrack = [];
  vi.useRealTimers();
});

describe("flushAll", () => {
  it("resolves after the timeout when a save never completes", async () => {
    add(never, "a.md");
    let done = false;
    const p = flushAll(3000).then(() => {
      done = true;
    });
    await vi.advanceTimersByTimeAsync(2999);
    expect(done).toBe(false);
    await vi.advanceTimersByTimeAsync(2);
    await p;
    expect(done).toBe(true);
  });
});

describe("window close", () => {
  it("destroys once when clean, even with a concurrent second request", async () => {
    add(ok, "a.md");
    void request();
    void request();
    await flushTimers();
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("asks when a note is unsaved; Close anyway destroys", async () => {
    add(conflict, "a.md");
    void request();
    await flushTimers();
    expect(document.body.textContent).toContain("Unsaved changes");
    expect(document.body.textContent).toContain("a.md");
    expect(destroy).not.toHaveBeenCalled();
    btn("Close anyway").click();
    await flushTimers();
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("Cancel keeps the window and a later close works again", async () => {
    const s = add(conflict, "a.md");
    void request();
    await flushTimers();
    btn("Cancel").click();
    await flushTimers();
    expect(destroy).not.toHaveBeenCalled();
    expect(document.querySelector(".y-modal-backdrop")).toBeNull();
    void request();
    await flushTimers();
    expect(document.querySelector(".y-modal-backdrop")).not.toBeNull();
    btn("Close anyway").click();
    await flushTimers();
    expect(destroy).toHaveBeenCalledTimes(1);
    s.dispose();
  });
});
