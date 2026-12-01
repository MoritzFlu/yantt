// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const destroy = vi.fn(async () => {});
let closeCb: ((e: { preventDefault(): void }) => unknown) | null = null;
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    onCloseRequested: async (cb: typeof closeCb) => {
      closeCb = cb;
    },
    destroy,
  }),
}));

const dispatch = vi.fn(async (_c: unknown) => ({ type: "ok" }));
const handlers = new Set<(e: unknown) => void>();
const handler = (e: unknown): void => handlers.forEach((h) => h(e));
vi.mock("../src/ipc", () => ({
  dispatch: (c: unknown) => dispatch(c),
  onCoreEvent: (h: (e: unknown) => void) => {
    handlers.add(h);
    return () => {
      handlers.delete(h);
    };
  },
}));

import { AutoSaver, type SaveTransport } from "../src/editor/autosave";
import { installCloseFlush, trackSaver } from "../src/views/editor";

let untrack: (() => void)[] = [];
function add(save: SaveTransport["save"], path: string): { saver: AutoSaver; calls: () => number } {
  let n = 0;
  const s = new AutoSaver(1, { save: (...a) => (n++, save(...a)) }, () => "text", { idleMs: 100000 });
  s.edited();
  untrack.push(trackSaver(s, path));
  return { saver: s, calls: () => n };
}
const saved: SaveTransport["save"] = async (_i, v) => ({ kind: "saved", version: v, hash: "h" });
const settle = async (): Promise<void> => {
  await vi.advanceTimersByTimeAsync(10);
};

beforeEach(async () => {
  vi.useFakeTimers();
  document.body.innerHTML = "";
  destroy.mockClear();
  dispatch.mockClear();
  await installCloseFlush();
});
afterEach(() => {
  untrack.forEach((u) => u());
  untrack = [];
  vi.useRealTimers();
});

describe("flush at the end of the session", () => {
  it("flushes the open notes and answers with the request id", async () => {
    const a = add(saved, "a.md");
    handler({ type: "flushRequested", data: { id: 7 } });
    await settle();
    expect(a.calls()).toBe(1);
    expect(dispatch).toHaveBeenCalledWith({ type: "flushDone", data: { id: 7 } });
  });

  it("still answers when a note cannot be saved", async () => {
    add(async () => ({ kind: "conflict", disk: "x", diskText: null }), "a.md");
    handler({ type: "flushRequested", data: { id: 8 } });
    await settle();
    expect(dispatch).toHaveBeenCalledWith({ type: "flushDone", data: { id: 8 } });
  });

  it("shares one flush with a close request that runs at the same time", async () => {
    const a = add(saved, "a.md");
    void closeCb!({ preventDefault: () => {} });
    handler({ type: "flushRequested", data: { id: 9 } });
    await settle();
    expect(a.calls()).toBe(1);
    expect(dispatch).toHaveBeenCalledWith({ type: "flushDone", data: { id: 9 } });
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("ignores other events", async () => {
    await settle();
    dispatch.mockClear();
    handler({ type: "toast", data: { message: "x" } });
    await settle();
    expect(dispatch).not.toHaveBeenCalled();
  });
});
