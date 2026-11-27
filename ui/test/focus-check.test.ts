import { describe, expect, it, vi } from "vitest";
import { setInvoke } from "../src/ipc";
import { installFocusCheck } from "../src/focus-check";

describe("focus check", () => {
  it("dispatches checkOpenDocs on focus, at most once per second", () => {
    const calls: unknown[] = [];
    setInvoke(async (_c, a) => {
      calls.push((a as { cmd: unknown }).cmd);
      return { type: "ok" };
    });
    let t = 10_000;
    const { remove } = installFocusCheck(window, () => t, 1000);
    window.dispatchEvent(new Event("focus"));
    window.dispatchEvent(new Event("focus"));
    expect(calls).toEqual([{ type: "checkOpenDocs" }]);
    t += 999;
    window.dispatchEvent(new Event("focus"));
    expect(calls).toHaveLength(1);
    t += 2;
    window.dispatchEvent(new Event("focus"));
    expect(calls).toHaveLength(2);
    remove();
    t += 5000;
    window.dispatchEvent(new Event("focus"));
    expect(calls).toHaveLength(2);
  });
});
