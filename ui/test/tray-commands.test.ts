// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

let queue: string[][] = [];
const dispatch = vi.fn(async (c: { type: string }) =>
  c.type === "takeTrayCommands" ? { type: "trayCommands", data: { ids: queue.shift() ?? [] } } : { type: "ok" },
);
let handler: ((e: unknown) => void) | null = null;
vi.mock("../src/ipc", () => ({
  dispatch: (c: { type: string }) => dispatch(c),
  onCoreEvent: (h: (e: unknown) => void) => {
    handler = h;
    return () => {
      handler = null;
    };
  },
}));

import { installTrayCommands, runTrayCommands } from "../src/tray";

beforeEach(() => {
  queue = [];
  dispatch.mockClear();
});

describe("tray commands", () => {
  it("runs the queued commands in order", async () => {
    queue = [["a", "b"]];
    const ran: string[] = [];
    await runTrayCommands({ run: async (id) => void ran.push(id), notify: () => {} });
    expect(ran).toEqual(["a", "b"]);
  });

  it("reports an unknown command and goes on", async () => {
    queue = [["nope", "b"]];
    const ran: string[] = [];
    const msgs: string[] = [];
    await runTrayCommands({
      run: async (id) => {
        if (id === "nope") throw new Error("unknown command: nope");
        ran.push(id);
      },
      notify: (m) => msgs.push(m),
    });
    expect(ran).toEqual(["b"]);
    expect(msgs).toHaveLength(1);
    expect(msgs[0]).toContain("nope");
  });

  it("takes the queue at startup and when announced", async () => {
    queue = [["x"], ["y"]];
    const ran: string[] = [];
    installTrayCommands({ run: async (id) => void ran.push(id), notify: () => {} });
    await vi.waitFor(() => expect(ran).toEqual(["x"]));
    handler!({ type: "trayCommands" });
    await vi.waitFor(() => expect(ran).toEqual(["x", "y"]));
  });
});
