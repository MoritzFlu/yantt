// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const destroy = vi.fn(async () => {});
const hide = vi.fn(async () => {});
let closeCb: ((e: { preventDefault(): void }) => unknown) | null = null;
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({
    onCloseRequested: async (cb: typeof closeCb) => {
      closeCb = cb;
    },
    destroy,
    hide,
  }),
}));

let status = false;
/** When set, the trayStatus reply waits for it. */
let statusGate: Promise<void> | null = null;
const dispatch = vi.fn(async (c: { type: string }) => {
  if (c.type !== "trayStatus") return { type: "ok" };
  const v = status;
  if (statusGate) await statusGate;
  return { type: "trayStatus", data: { hideOnClose: v } };
});
const handlers = new Set<(e: unknown) => void>();
const handler = (e: unknown): void => handlers.forEach((h) => h(e));
vi.mock("../src/ipc", () => ({
  dispatch: (c: { type: string }) => dispatch(c),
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
function add(t: SaveTransport, path: string): void {
  const s = new AutoSaver(1, t, () => "text", { idleMs: 100000 });
  s.edited();
  untrack.push(trackSaver(s, path));
}
const ok: SaveTransport = { save: async (_i, v) => ({ kind: "saved", version: v, hash: "h" }) };
const conflict: SaveTransport = { save: async () => ({ kind: "conflict", disk: "x", diskText: null }) };
const settle = async (): Promise<void> => {
  await vi.advanceTimersByTimeAsync(10);
};
const request = (): void => void closeCb!({ preventDefault: () => {} });
const btn = (label: string): HTMLButtonElement =>
  [...document.querySelectorAll<HTMLButtonElement>(".y-modal-btn")].find((b) => b.textContent === label)!;

async function install(hideOnClose: boolean): Promise<void> {
  status = hideOnClose;
  await installCloseFlush();
  await settle();
}

beforeEach(() => {
  vi.useFakeTimers();
  document.body.innerHTML = "";
  destroy.mockClear();
  hide.mockReset();
  hide.mockImplementation(async () => {});
  dispatch.mockClear();
  statusGate = null;
});
afterEach(() => {
  untrack.forEach((u) => u());
  untrack = [];
  vi.useRealTimers();
});

describe("close with a tray", () => {
  it("flushes, then hides instead of destroying", async () => {
    await install(true);
    add(ok, "a.md");
    request();
    await settle();
    expect(hide).toHaveBeenCalledTimes(1);
    expect(destroy).not.toHaveBeenCalled();
  });

  it("quits as before when there is no tray", async () => {
    await install(false);
    add(ok, "a.md");
    request();
    await settle();
    expect(hide).not.toHaveBeenCalled();
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("follows trayChanged", async () => {
    await install(false);
    handler({ type: "trayChanged", data: { hideOnClose: true } });
    request();
    await settle();
    expect(hide).toHaveBeenCalledTimes(1);
    handler({ type: "trayChanged", data: { hideOnClose: false } });
    request();
    await settle();
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("stays visible with a message when a note cannot be saved", async () => {
    await install(true);
    add(conflict, "a.md");
    request();
    await settle();
    expect(hide).not.toHaveBeenCalled();
    expect(destroy).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain("a.md");
    expect(document.querySelector(".y-modal-backdrop")).toBeNull();
    // A later close works again.
    request();
    await settle();
    expect(document.querySelectorAll(".y-toast").length).toBe(2);
  });

  it("closes the normal way when hiding fails", async () => {
    await install(true);
    hide.mockRejectedValue(new Error("no"));
    vi.spyOn(console, "warn").mockImplementation(() => {});
    add(ok, "a.md");
    request();
    await settle();
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("Quit from the tray flushes, asks about unsaved notes and destroys", async () => {
    await install(true);
    add(conflict, "a.md");
    handler({ type: "quitRequested" });
    await settle();
    expect(hide).not.toHaveBeenCalled();
    expect(document.body.textContent).toContain("Unsaved changes");
    btn("Close anyway").click();
    await settle();
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("Quit with everything saved destroys at once", async () => {
    await install(true);
    add(ok, "a.md");
    handler({ type: "quitRequested" });
    await settle();
    expect(destroy).toHaveBeenCalledTimes(1);
    expect(hide).not.toHaveBeenCalled();
  });

  it("runs a Quit that arrives while the window is being hidden", async () => {
    await install(true);
    let release!: () => void;
    const slow: SaveTransport = {
      save: (_i, v) =>
        new Promise((r) => {
          release = () => r({ kind: "saved", version: v, hash: "h" });
        }),
    };
    add(slow, "a.md");
    request();
    await settle();
    handler({ type: "quitRequested" });
    await settle();
    expect(destroy).not.toHaveBeenCalled();
    release();
    await settle();
    expect(hide).toHaveBeenCalledTimes(1);
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("ignores a trayStatus reply that is older than a trayChanged", async () => {
    let open!: () => void;
    statusGate = new Promise((r) => {
      open = r;
    });
    status = false;
    const done = installCloseFlush();
    await settle();
    handler({ type: "trayChanged", data: { hideOnClose: true } });
    open();
    await done;
    await settle();
    request();
    await settle();
    expect(hide).toHaveBeenCalledTimes(1);
    expect(destroy).not.toHaveBeenCalled();
  });
});
