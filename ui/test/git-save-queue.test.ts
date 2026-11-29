// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AutoSaver, type SaveResult, type SaveTransport } from "../src/editor/autosave";
import { EditorController } from "../src/editor/controller";
import { flushUnder, installCoreEvents, registerController, underRoot, unregisterController } from "../src/editor/controllers";
import { emitCoreEvent, setInvoke } from "../src/ipc";
import { GitStore } from "../src/git/store";
import { defaultTransport } from "../src/views/editor";

Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect = () => new DOMRect();

const META = { eol: "lf", bom: false, finalNewline: true } as const;
let made: EditorController[] = [];
const store = new GitStore({ status: async () => [] });
const git = { store: () => store, markResolved: async () => undefined };

function make(path: string, transport: SaveTransport, id: number, text = "a\n"): EditorController {
  const root = document.createElement("div");
  document.body.append(root);
  const c = new EditorController({ root, path, docId: id, base: "h0", text, meta: META, transport, git });
  registerController(c);
  made.push(c);
  return c;
}
const edit = (c: EditorController, s: string): void => c.view.dispatch({ changes: { from: 0, insert: s } });

beforeEach(() => {
  vi.useFakeTimers();
  document.body.innerHTML = "";
  installCoreEvents();
});
afterEach(() => {
  for (const c of made) {
    unregisterController(c);
    c.dispose();
  }
  made = [];
  vi.useRealTimers();
});

describe("save queued during a git operation", () => {
  it("defaultTransport maps the saveQueued reply", async () => {
    setInvoke(async () => ({ type: "saveQueued", data: { id: 1, version: 3 } }));
    expect(await defaultTransport.save(1, 3, "h", false, "x")).toEqual({ kind: "queued", version: 3 });
  });

  it("shows 'queued' (not an error), stays dirty and does not save again", async () => {
    const calls: number[] = [];
    const statuses: string[] = [];
    const t: SaveTransport = {
      async save(_i, v) {
        calls.push(v);
        return { kind: "queued", version: v };
      },
    };
    const s = new AutoSaver(1, t, () => "x", { base: "h0", onStatus: (x) => statuses.push(x), onError: () => statuses.push("ERROR") });
    s.edited();
    await vi.advanceTimersByTimeAsync(1000);
    expect(s.status).toBe("queued");
    expect(s.dirty).toBe(true);
    s.edited();
    await vi.advanceTimersByTimeAsync(5000);
    expect(calls).toEqual([1]);
    expect(s.status).toBe("queued");
    await s.flush();
    expect(calls).toEqual([1]);
    expect(statuses).not.toContain("ERROR");
  });

  it("saveReplayed (saved) adopts the new hash and goes clean", async () => {
    const results: SaveResult[] = [{ kind: "queued", version: 1 }];
    const bases: string[] = [];
    const t: SaveTransport = {
      async save(_i, _v, base) {
        bases.push(base);
        return results.shift() ?? { kind: "saved", version: 9, hash: "h9" };
      },
    };
    const c = make("n.md", t, 1);
    edit(c, "X");
    await vi.advanceTimersByTimeAsync(1000);
    expect(c.saver.status).toBe("queued");
    emitCoreEvent({ type: "saveReplayed", data: { id: 1, version: 1, outcome: "saved", hash: "hNew" } });
    await vi.advanceTimersByTimeAsync(0);
    expect(c.saver.status).toBe("clean");
    expect(c.base).toBe("hNew");
    expect(c.dirty()).toBe(false);
  });

  it("an edit while queued is saved after the replay, based on the replayed hash", async () => {
    const calls: { v: number; base: string }[] = [];
    const t: SaveTransport = {
      async save(_i, v, base) {
        calls.push({ v, base });
        return calls.length === 1 ? { kind: "queued", version: v } : { kind: "saved", version: v, hash: "h2" };
      },
    };
    const c = make("n.md", t, 1);
    edit(c, "X");
    await vi.advanceTimersByTimeAsync(1000);
    edit(c, "Y");
    emitCoreEvent({ type: "saveReplayed", data: { id: 1, version: 1, outcome: "saved", hash: "hR" } });
    await vi.advanceTimersByTimeAsync(1500);
    expect(calls).toEqual([
      { v: 1, base: "h0" },
      { v: 2, base: "hR" },
    ]);
    expect(c.saver.status).toBe("clean");
  });

  it("a replay that conflicted or failed retries as a normal save (which reports the real cause)", async () => {
    let n = 0;
    const t: SaveTransport = {
      async save(_i, v) {
        n++;
        return n === 1 ? { kind: "queued", version: v } : { kind: "conflict", disk: "d", diskText: "other\n" };
      },
    };
    const c = make("n.md", t, 1);
    edit(c, "X");
    await vi.advanceTimersByTimeAsync(1000);
    emitCoreEvent({ type: "saveReplayed", data: { id: 1, version: 1, outcome: "conflict", hash: null } });
    await vi.advanceTimersByTimeAsync(1500);
    expect(n).toBe(2);
    expect(c.banner.shown).toBe(true);
  });

  it("a replay event that overtakes the save reply is still applied", async () => {
    let release!: (r: SaveResult) => void;
    const t: SaveTransport = { save: () => new Promise((r) => (release = r)) };
    const c = make("n.md", t, 1);
    edit(c, "X");
    await vi.advanceTimersByTimeAsync(1000);
    emitCoreEvent({ type: "saveReplayed", data: { id: 1, version: 1, outcome: "saved", hash: "hE" } });
    release({ kind: "queued", version: 1 });
    await vi.advanceTimersByTimeAsync(0);
    expect(c.saver.status).toBe("clean");
    expect(c.base).toBe("hE");
  });
});

describe("flushRequest", () => {
  it("underRoot", () => {
    expect(underRoot("a/b.md", "")).toBe(true);
    expect(underRoot("a/b.md", ".")).toBe(true);
    expect(underRoot("a/b.md", "a")).toBe(true);
    expect(underRoot("ab/c.md", "a")).toBe(false);
  });

  it("flushes the dirty docs under the root only, then answers flushDone", async () => {
    const saved: string[] = [];
    const t: SaveTransport = {
      async save(id, v) {
        saved.push(`doc${id}`);
        return { kind: "saved", version: v, hash: `h${id}` };
      },
    };
    const inside = make("repo/x.md", t, 1);
    const outside = make("other/y.md", t, 2);
    edit(inside, "X");
    edit(outside, "Y");
    const done: unknown[] = [];
    setInvoke(async (_c, a) => {
      const cmd = (a as { cmd: { type: string; data: unknown } }).cmd;
      if (cmd.type === "flushDone") done.push(cmd.data);
      return { type: "ok" };
    });
    emitCoreEvent({ type: "flushRequest", data: { root: "repo", id: 7 } });
    await vi.advanceTimersByTimeAsync(10);
    expect(saved).toEqual(["doc1"]);
    expect(done).toEqual([{ id: 7 }]);
    expect(outside.dirty()).toBe(true);
  });

  it("answers flushDone even when a save hangs (after 3 s)", async () => {
    const t: SaveTransport = { save: () => new Promise(() => {}) };
    const c = make("n.md", t, 1);
    edit(c, "X");
    const done: unknown[] = [];
    setInvoke(async (_c, a) => {
      const cmd = (a as { cmd: { type: string; data: unknown } }).cmd;
      if (cmd.type === "flushDone") done.push(cmd.data);
      return { type: "ok" };
    });
    const p = flushUnder("", 3);
    await vi.advanceTimersByTimeAsync(3100);
    await p;
    expect(done).toEqual([{ id: 3 }]);
  });
});
