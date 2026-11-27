import { describe, expect, it } from "vitest";
import { dispatch, emitCoreEvent, onCoreEvent, setInvoke } from "../src/ipc";

describe("ipc", () => {
  it("dispatch passes cmd and returns the result", async () => {
    const calls: unknown[] = [];
    setInvoke(async (cmd, args) => {
      calls.push([cmd, args]);
      return { type: "ok" };
    });
    const r = await dispatch({ type: "getStartup" });
    expect(r).toEqual({ type: "ok" });
    expect(calls).toEqual([["dispatch", { cmd: { type: "getStartup" } }]]);
  });

  it("delivers events and supports unsubscribe", () => {
    const got: unknown[] = [];
    const off = onCoreEvent((p) => got.push(p));
    emitCoreEvent(1);
    off();
    emitCoreEvent(2);
    expect(got).toEqual([1]);
  });
});
