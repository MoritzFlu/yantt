import { describe, expect, it } from "vitest";
import { Registry, commands, runCommand } from "../src/registry";

describe("Registry", () => {
  it("registers, gets and keeps insertion order", () => {
    const r = new Registry<number>();
    r.register("b", 2);
    r.register("a", 1);
    expect(r.get("a")).toBe(1);
    expect(r.get("x")).toBeUndefined();
    expect(r.has("b")).toBe(true);
    expect(r.all()).toEqual([2, 1]);
  });

  it("throws on duplicate id", () => {
    const r = new Registry<number>();
    r.register("a", 1);
    expect(() => r.register("a", 2)).toThrow("duplicate id: a");
  });
});

describe("runCommand", () => {
  it("throws on unknown command", async () => {
    await expect(runCommand("nope")).rejects.toThrow("unknown command: nope");
  });

  it("skips when when() is false", async () => {
    let ran = false;
    commands.register("t.skip", { id: "t.skip", title: "s", run: () => { ran = true; }, when: () => false });
    await runCommand("t.skip");
    expect(ran).toBe(false);
  });

  it("awaits run", async () => {
    let done = false;
    commands.register("t.run", {
      id: "t.run",
      title: "r",
      run: async () => {
        await Promise.resolve();
        done = true;
      },
    });
    await runCommand("t.run");
    expect(done).toBe(true);
  });
});
