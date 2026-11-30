import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AutoSaver, type SaveTransport } from "../src/editor/autosave";

type Res = Parameters<Parameters<Promise<Awaited<ReturnType<SaveTransport["save"]>>>["then"]>[0] & object>[0];

function fake() {
  const calls: { version: number; base: string; force: boolean; text: string; resolve(r: Res): void; reject(e: unknown): void }[] = [];
  let inflight = 0;
  let maxInflight = 0;
  const transport: SaveTransport = {
    save(_id, version, base, force, text) {
      inflight++;
      maxInflight = Math.max(maxInflight, inflight);
      return new Promise((resolve, reject) => {
        calls.push({
          version,
          base,
          force,
          text,
          resolve: (r) => {
            inflight--;
            resolve(r);
          },
          reject: (e) => {
            inflight--;
            reject(e);
          },
        });
      });
    },
  };
  return { transport, calls, max: () => maxInflight };
}

const ok = (v: number): Res => ({ kind: "saved", version: v, hash: "h" });
const tick = () => vi.advanceTimersByTimeAsync(0);

describe("AutoSaver", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("a forced save without new edits sends a version newer than the last saved one", async () => {
    const f = fake();
    const s = new AutoSaver(1, f.transport, () => "t");
    s.edited();
    await vi.advanceTimersByTimeAsync(1000);
    f.calls[0]!.resolve(ok(1));
    await tick();
    const p = s.saveForced();
    await tick();
    expect(f.calls[1]!.version).toBeGreaterThan(1);
    expect(f.calls[1]!.force).toBe(true);
    f.calls[1]!.resolve(ok(2));
    await p;
    expect(s.status).toBe("clean");
  });

  it("a forced save of a never-edited note does not send version 0", async () => {
    const f = fake();
    const s = new AutoSaver(1, f.transport, () => "t");
    const p = s.saveForced();
    await tick();
    expect(f.calls[0]!.version).toBeGreaterThan(0);
    f.calls[0]!.resolve(ok(1));
    await p;
  });

  it("idle triggers one save", async () => {
    const f = fake();
    const s = new AutoSaver(1, f.transport, () => "t");
    s.edited();
    s.edited();
    expect(s.status).toBe("dirty");
    await vi.advanceTimersByTimeAsync(999);
    expect(f.calls.length).toBe(0);
    await vi.advanceTimersByTimeAsync(1);
    expect(f.calls.length).toBe(1);
    expect(f.calls[0]!.version).toBe(2);
    expect(s.status).toBe("saving");
    f.calls[0]!.resolve(ok(2));
    await tick();
    expect(s.status).toBe("clean");
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.calls.length).toBe(1);
  });

  it("coalesces edits during an in-flight save into one follow-up", async () => {
    const f = fake();
    const s = new AutoSaver(1, f.transport, () => "t");
    s.edited();
    await vi.advanceTimersByTimeAsync(1000);
    s.edited();
    s.edited();
    s.edited();
    await vi.advanceTimersByTimeAsync(3000);
    expect(f.calls.length).toBe(1);
    f.calls[0]!.resolve(ok(1));
    await tick();
    expect(s.status).toBe("dirty");
    await vi.advanceTimersByTimeAsync(1000);
    expect(f.calls.length).toBe(2);
    expect(f.calls[1]!.version).toBeGreaterThan(f.calls[0]!.version);
    f.calls[1]!.resolve(ok(f.calls[1]!.version));
    await tick();
    expect(s.status).toBe("clean");
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.calls.length).toBe(2);
  });

  it("idle and flush overlap never run concurrent saves", async () => {
    const f = fake();
    const s = new AutoSaver(1, f.transport, () => "t");
    s.edited();
    await vi.advanceTimersByTimeAsync(1000);
    s.edited();
    const fl = s.flush();
    await tick();
    expect(f.calls.length).toBe(1);
    f.calls[0]!.resolve(ok(1));
    await tick();
    expect(f.calls.length).toBe(2);
    await vi.advanceTimersByTimeAsync(2000);
    expect(f.calls.length).toBe(2);
    f.calls[1]!.resolve(ok(2));
    await fl;
    expect(s.status).toBe("clean");
    expect(f.max()).toBe(1);
    expect(f.calls.map((c) => c.version)).toEqual([1, 2]);
  });

  it("conflict stops further saves", async () => {
    const f = fake();
    const onConflict = vi.fn();
    const s = new AutoSaver(1, f.transport, () => "t", { onConflict });
    s.edited();
    await vi.advanceTimersByTimeAsync(1000);
    f.calls[0]!.resolve({ kind: "conflict", disk: "d", diskText: "disk text" });
    await tick();
    expect(s.status).toBe("conflict");
    expect(s.lastConflict).toEqual({ kind: "conflict", disk: "d", diskText: "disk text" });
    expect(onConflict).toHaveBeenCalledOnce();
    s.edited();
    await s.flush();
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.calls.length).toBe(1);
    expect(s.status).toBe("conflict");
  });

  it("missing halts like a conflict and is recorded", async () => {
    const f = fake();
    const onConflict = vi.fn();
    const s = new AutoSaver(1, f.transport, () => "t", { onConflict });
    s.edited();
    await vi.advanceTimersByTimeAsync(1000);
    f.calls[0]!.resolve({ kind: "missing" });
    await tick();
    expect(s.status).toBe("conflict");
    expect(s.lastConflict).toEqual({ kind: "missing" });
    expect(onConflict).toHaveBeenCalledOnce();
    s.edited();
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.calls.length).toBe(1);
  });

  it("sends base from Opened and updates it from Saved", async () => {
    const f = fake();
    const s = new AutoSaver(1, f.transport, () => "t", { base: "h0" });
    s.edited();
    await vi.advanceTimersByTimeAsync(1000);
    expect(f.calls[0]!.base).toBe("h0");
    expect(f.calls[0]!.force).toBe(false);
    f.calls[0]!.resolve({ kind: "saved", version: 1, hash: "h1" });
    await tick();
    s.edited();
    await vi.advanceTimersByTimeAsync(1000);
    expect(f.calls[1]!.base).toBe("h1");
  });

  it("error then edited retries with a higher version", async () => {
    const f = fake();
    const onError = vi.fn();
    const s = new AutoSaver(1, f.transport, () => "t", { onError });
    s.edited();
    await vi.advanceTimersByTimeAsync(1000);
    f.calls[0]!.reject(new Error("boom"));
    await tick();
    expect(s.status).toBe("error");
    expect(onError).toHaveBeenCalledOnce();
    s.edited();
    await vi.advanceTimersByTimeAsync(1000);
    expect(f.calls.length).toBe(2);
    expect(f.calls[1]!.version).toBeGreaterThan(f.calls[0]!.version);
  });

  it("staleVersion error halts autosave and reports once", async () => {
    const f = fake();
    const onError = vi.fn();
    const s = new AutoSaver(1, f.transport, () => "t", { idleMs: 10, onError });
    s.edited();
    await vi.advanceTimersByTimeAsync(10);
    f.calls[0]!.reject({ kind: "staleVersion", message: "stale" });
    await tick();
    expect(s.status).toBe("error");
    s.edited();
    await vi.advanceTimersByTimeAsync(100);
    await s.flush();
    expect(f.calls.length).toBe(1);
    expect(onError).toHaveBeenCalledTimes(1);
  });
});
