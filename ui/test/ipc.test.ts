import { describe, expect, it } from "vitest";
import { dispatch, emitCoreEvent, onCoreEvent, setInvoke } from "../src/ipc";

describe("ipc", () => {
  it("dispatch passes cmd and returns the result", async () => {
    const calls: unknown[] = [];
    setInvoke(async (cmd, args) => {
      calls.push([cmd, args]);
      return 42;
    });
    const r = await dispatch<number>({ kind: "x" });
    expect(r).toBe(42);
    expect(calls).toEqual([["dispatch", { cmd: { kind: "x" } }]]);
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
