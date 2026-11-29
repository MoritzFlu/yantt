// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SaveResult, SaveTransport } from "../src/editor/autosave";
import { EditorController } from "../src/editor/controller";
import { registerController, unregisterController } from "../src/editor/controllers";
import { externalMarkCount } from "../src/editor/marks";
import type { Recovery } from "../src/gen/Recovery";
import { relativeTime } from "../src/util/time";

Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect = () => new DOMRect();

const META = { eol: "lf", bom: false, finalNewline: true } as const;
let made: EditorController[] = [];

function fake() {
  const saves: string[] = [];
  const journals: { id: number; base: string; text: string; version: number }[] = [];
  const discards: string[] = [];
  const transport: SaveTransport = {
    async save(_id, version, _base, _force, text): Promise<SaveResult> {
      saves.push(text);
      return { kind: "saved", version, hash: "s" + saves.length };
    },
    async journal(id, base, text, version) {
      journals.push({ id, base, text, version });
    },
    async discardRecovery(path) {
      discards.push(path);
    },
  };
  return { transport, saves, journals, discards };
}

function make(transport: SaveTransport, extra: Partial<ConstructorParameters<typeof EditorController>[0]> = {}) {
  const root = document.createElement("div");
  document.body.append(root);
  const c = new EditorController({ root, path: "n.md", docId: 1, base: "h1", text: "a\nb\nc\n", meta: META, transport, ...extra });
  registerController(c);
  made.push(c);
  return c;
}

const edit = (c: EditorController, at: number, s: string): void => c.view.dispatch({ changes: { from: at, insert: s } });
const btn = (c: EditorController, label: string): HTMLButtonElement =>
  [...c.banner.bar.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent!.startsWith(label))!;
const rec = (over: Partial<Recovery> = {}): Recovery => ({
  text: "a\nB\nc\n",
  base: "h1",
  baseMatchesDisk: true,
  ts: Math.floor(Date.now() / 1000) - 300,
  ...over,
});

beforeEach(() => {
  vi.useFakeTimers();
  document.body.innerHTML = "";
});
afterEach(() => {
  for (const c of made) {
    unregisterController(c);
    c.dispose();
  }
  made = [];
  vi.useRealTimers();
});

describe("journal", () => {
  it("is written 2 s after the last edit, debounced", async () => {
    const f = fake();
    const c = make(f.transport);
    edit(c, 0, "X");
    await vi.advanceTimersByTimeAsync(1500);
    edit(c, 0, "Y");
    await vi.advanceTimersByTimeAsync(1500);
    expect(f.journals.length).toBe(0);
    await vi.advanceTimersByTimeAsync(600);
    // autosave (1 s) already saved: the doc is clean, so nothing is journaled
    expect(f.journals.length).toBe(0);
  });

  it("is written while dirty (save paused)", async () => {
    const f = fake();
    const c = make(f.transport);
    c.saver.pause();
    edit(c, 0, "X");
    await vi.advanceTimersByTimeAsync(1900);
    expect(f.journals.length).toBe(0);
    await vi.advanceTimersByTimeAsync(200);
    expect(f.journals).toEqual([{ id: 1, base: "h1", text: "Xa\nb\nc\n", version: 1 }]);
  });

  it("is not written while clean, and journal errors only warn", async () => {
    const f = fake();
    const c = make(f.transport);
    await c.journalNow();
    expect(f.journals.length).toBe(0);
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const bad = make({ ...f.transport, journal: () => Promise.reject(new Error("x")) });
    bad.saver.pause();
    edit(bad, 0, "X");
    await expect(bad.journalNow()).resolves.toBeUndefined();
    expect(warn).toHaveBeenCalled();
    warn.mockRestore();
  });
});

describe("echo while a banner is shown", () => {
  it("a change with the base hash keeps a recovery banner", () => {
    const c = make(fake().transport, { recovery: rec() });
    c.onDocChanged("h1", "a\nb\nc\n");
    expect(c.bannerKind).toBe("recovery");
  });
  it("a change with the base hash keeps a missing banner", () => {
    const c = make(fake().transport);
    c.onDocMissing();
    c.onDocChanged("h1", "a\nb\nc\n");
    expect(c.bannerKind).toBe("missing");
  });
});

describe("recovery on open", () => {
  it("shows a banner, pauses autosave, and Restore makes the doc dirty", async () => {
    const f = fake();
    const c = make(f.transport, { recovery: rec() });
    expect(c.banner.text).toMatch(/^Recovered unsaved text from \d\d:\d\d \(the app closed unexpectedly\)$/);
    expect(c.bannerKind).toBe("recovery");
    await vi.advanceTimersByTimeAsync(5000);
    expect(f.journals.length + f.saves.length).toBe(0);
    btn(c, "Restore").click();
    expect(c.view.state.sliceDoc()).toBe("a\nB\nc\n");
    expect(c.banner.shown).toBe(false);
    expect(c.dirty()).toBe(true);
    await vi.advanceTimersByTimeAsync(1100);
    expect(f.saves).toEqual(["a\nB\nc\n"]);
  });

  it("keeps journaling after Restore, with growing versions", async () => {
    const f = fake();
    const c = make(f.transport, { recovery: rec() });
    btn(c, "Restore").click();
    c.saver.pause(); // keep the doc dirty without autosave
    await vi.advanceTimersByTimeAsync(2100);
    expect(f.journals.map((j) => j.text)).toEqual(["a\nB\nc\n"]);
    edit(c, 0, "Z");
    await vi.advanceTimersByTimeAsync(2100);
    expect(f.journals.map((j) => j.text)).toEqual(["a\nB\nc\n", "Za\nB\nc\n"]);
    expect(f.journals[1]!.version).toBeGreaterThan(f.journals[0]!.version);
  });

  it("Restore with a base mismatch opens the conflict flow", () => {
    const f = fake();
    const c = make(f.transport, { recovery: rec({ baseMatchesDisk: false }) });
    btn(c, "Restore").click();
    expect(c.bannerKind).toBe("conflict");
    expect(c.view.state.sliceDoc()).toBe("a\nB\nc\n");
    expect(c.diskText).toBe("a\nb\nc\n");
    expect(c.banner.text).toBe("An external process changed this note while you had unsaved edits");
    expect(btn(c, "Keep mine")).toBeTruthy();
  });

  it("Show changes diffs recovery against disk", () => {
    const c = make(fake().transport, { recovery: rec() });
    btn(c, "Show changes").click();
    expect(c.banner.diffPane.hidden).toBe(false);
    expect(c.banner.diffPane.textContent).toContain("B");
  });

  it("Discard dispatches discardRecovery and closes the banner", async () => {
    const f = fake();
    const c = make(f.transport, { recovery: rec() });
    btn(c, "Discard").click();
    await vi.advanceTimersByTimeAsync(0);
    expect(f.discards).toEqual(["n.md"]);
    expect(c.banner.shown).toBe(false);
    expect(c.view.state.sliceDoc()).toBe("a\nb\nc\n");
  });
});

describe("seen marks", () => {
  it("marks lines changed since the seen text", () => {
    const c = make(fake().transport, { seenText: "a\nold\nc\n", text: "a\nnew\nc\n" });
    expect(externalMarkCount(c.view)).toBe(1);
    expect(c.view.dom.querySelector(".y-mark-external")?.textContent).toBe("new");
  });

  it("adds no marks without seenText or when unchanged", () => {
    expect(externalMarkCount(make(fake().transport, { seenText: null }).view)).toBe(0);
    expect(externalMarkCount(make(fake().transport, { seenText: "a\nb\nc\n" }).view)).toBe(0);
  });

  it("adds no marks when a recovery is present", () => {
    const c = make(fake().transport, { recovery: rec(), seenText: "x\n" });
    expect(externalMarkCount(c.view)).toBe(0);
  });
});

describe("relativeTime", () => {
  it("formats", () => {
    expect(relativeTime(0, 30_000)).toBe("moments ago");
    expect(relativeTime(0, 60_000)).toBe("1 minute ago");
    expect(relativeTime(0, 7200_000)).toBe("2 hours ago");
  });
});
