// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ChangeOrigin } from "../src/gen/ChangeOrigin";
import type { ChangedNote } from "../src/gen/ChangedNote";
import type { SaveResult, SaveTransport } from "../src/editor/autosave";
import { conflictText } from "../src/editor/changes";
import type { EditorController } from "../src/editor/controller";
import { EditorFixture, type MakeOptions } from "./support/editor-fixture";
import { installCoreEvents } from "../src/editor/controllers";
import { externalMarkCount } from "../src/editor/marks";
import { emitCoreEvent } from "../src/ipc";
import { ChangesStore, decorateChanged, sourceName, sourceWhen, type ChangesDeps } from "../src/notes/changes";
import { toast, toastError } from "../src/shell/toast";
import { ChangesView } from "../src/views/changes";

const NOW = Date.UTC(2026, 10, 29, 12, 0, 0);
const sock = (o: Partial<ChangeOrigin> = {}): ChangeOrigin => ({ kind: "socket", op: "replace", client: "claude-code", at: NOW - 120_000, ...o });
const tick = () => new Promise((r) => setTimeout(r, 0));

const fx = new EditorFixture();
const make = (path = "n.md", id = 1, text = "a\nb\nc\nd\ne\n", transport?: SaveTransport, extra: MakeOptions = {}): EditorController =>
  fx.make({ path, docId: id, text, ...(transport ? { transport } : {}), ...extra });
const changed = (id: number, hash: string, text: string, origin: ChangeOrigin): void => emitCoreEvent({ type: "docChanged", data: { id, hash, text, origin } });

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  document.body.innerHTML = "";
  installCoreEvents();
});
afterEach(() => {
  fx.disposeAll();
  vi.useRealTimers();
});

describe("local origin (the user's own actions)", () => {
  it("is applied to a clean open note without marks", () => {
    const c = make();
    changed(1, "h2", "a\nB\nc\nd\ne\n", { kind: "local", op: null, client: null, at: NOW });
    expect(c.view.state.sliceDoc()).toBe("a\nB\nc\nd\ne\n");
    expect(externalMarkCount(c.view)).toBe(0);
    expect(c.base).toBe("h2");
  });

  it("is not marked when it explains the seen snapshot of a reopened note", () => {
    const c = make("m.md", 2, "a\nB\nc\n", undefined, { seenText: "a\nb\nc\n", seenOrigin: { kind: "local", op: null, client: null, at: NOW } });
    expect(externalMarkCount(c.view)).toBe(0);
  });

  it("an agent change is still marked", () => {
    const c = make();
    changed(1, "h2", "a\nB\nc\nd\ne\n", sock());
    expect(externalMarkCount(c.view)).toBe(1);
  });
});

describe("conflict banner names the cause", () => {
  it("texts per origin", () => {
    expect(conflictText(sock())).toBe("claude-code rewrote this note while you had unsaved edits");
    expect(conflictText(sock({ op: "append_section" }))).toBe("claude-code added to this note while you had unsaved edits");
    expect(conflictText(sock({ client: null }))).toBe("An external process rewrote this note while you had unsaved edits");
    expect(conflictText({ kind: "external", op: null, client: null, at: 1 })).toBe("An external process changed this note while you had unsaved edits");
    expect(conflictText({ kind: "git", op: "pull", client: null, at: 1 })).toBe("git pull changed this note while you had unsaved edits");
    expect(conflictText(undefined)).toBe("An external process changed this note while you had unsaved edits");
  });

  it("a docChanged on a dirty note shows the agent's name and key hints", () => {
    const c = make();
    c.view.dispatch({ changes: { from: 2, insert: "x" } });
    changed(1, "h2", "a\nB\nc\nd\ne\n", sock());
    expect(c.bannerKind).toBe("conflict");
    expect(c.banner.text).toBe("claude-code rewrote this note while you had unsaved edits");
    expect(c.banner.bar.querySelector(".y-banner-hint")!.textContent).toMatch(/Reload.*Keep mine.*Esc/);
    const labels = [...c.banner.bar.querySelectorAll("button")].map((b) => b.textContent);
    expect(labels).toEqual(["Show changes (Alt+D)", "Reload (Alt+R)", "Keep mine (Alt+K)"]);
  });

  it("a refused save carries the origin of the conflict reply", async () => {
    const transport: SaveTransport = {
      save: async (): Promise<SaveResult> => ({ kind: "conflict", disk: "hd", diskText: "disk\n", origin: sock({ client: "agent-x" }) }),
    };
    const c = make("n.md", 1, "a\n", transport);
    c.view.dispatch({ changes: { from: 1, insert: "x" } });
    await vi.advanceTimersByTimeAsync(1100);
    expect(c.bannerKind).toBe("conflict");
    expect(c.banner.text).toBe("agent-x rewrote this note while you had unsaved edits");
  });

  it("the recovery banner shows the time and the cause", () => {
    const ts = Math.floor(new Date(2026, 10, 29, 9, 5).getTime() / 1000);
    const c = make("n.md", 1, "a\n", undefined, { recovery: { text: "x\n", base: "h1", baseMatchesDisk: true, ts } });
    expect(c.banner.text).toBe("Recovered unsaved text from 09:05 (the app closed unexpectedly)");
  });
});

describe("changes store and view", () => {
  const closed = (path: string, o: ChangeOrigin, line = 3, snippet = "two"): ChangedNote => ({ path, origin: o, at: o.at, line, snippet });
  function deps(list: ChangedNote[]): ChangesDeps & { seen: string[] } {
    const seen: string[] = [];
    return {
      seen,
      changed: vi.fn(async () => ({ notes: list, indexing: false })),
      markSeen: vi.fn(async (p: string) => void seen.push(p)),
    };
  }

  it("merges marks of open notes with closed notes from the core, newest first", async () => {
    const c = make("open.md");
    changed(1, "h2", "a\nB\nc\nd\ne\n", sock({ at: NOW - 60_000 }));
    const store = new ChangesStore(deps([closed("old.md", sock({ at: NOW - 3_600_000, client: "agent-x" })), closed("open.md", sock())]));
    await store.refresh();
    const g = store.groups();
    expect(g.map((x) => [x.path, x.open])).toEqual([
      ["open.md", true],
      ["old.md", false],
    ]);
    expect(g[0]!.rows[0]).toMatchObject({ line: 2, snippet: "B" });
    expect(g[1]!.rows[0]).toMatchObject({ line: 3, snippet: "two" });
    expect(c.path).toBe("open.md");
  });

  it("renders rows with source, time and first changed line; click jumps; Keep all marks seen", async () => {
    const d = deps([closed("old.md", sock({ at: NOW - 3_600_000, client: "agent-x" }), 7, "the new line")]);
    const store = new ChangesStore(d);
    await store.refresh();
    const open = vi.fn();
    const v = new ChangesView({ store: () => store, open });
    const host = document.body.appendChild(document.createElement("div"));
    v.mount(host);
    const row = host.querySelector<HTMLButtonElement>(".y-chg-row")!;
    expect(row.querySelector(".y-chg-src")!.textContent).toBe("agent-x · 1 hour ago");
    expect(row.querySelector(".y-chg-line")!.textContent).toBe("L7 · the new line");
    row.click();
    expect(open).toHaveBeenCalledWith("old.md", { line: 7 });
    host.querySelector<HTMLButtonElement>(".y-chg-keep")!.click();
    await vi.advanceTimersByTimeAsync(0);
    expect(d.seen).toEqual(["old.md"]);
    expect(host.querySelector(".y-chg-row")).toBeNull();
    expect(host.textContent).toContain("Nothing changed since you looked");
    v.dispose();
  });

  it("Keep all on an open note removes its marks; arrows move between buttons", async () => {
    const c = make("open.md");
    changed(1, "h2", "a\nB\nc\nD\ne\n", sock());
    const store = new ChangesStore(deps([]));
    store.recompute();
    const v = new ChangesView({ store: () => store, open: vi.fn() });
    const host = document.body.appendChild(document.createElement("div"));
    v.mount(host);
    const btns = [...host.querySelector(".y-changes")!.querySelectorAll<HTMLButtonElement>("button")];
    // B and D are separate hunks (ux4#16): one row each.
    expect(btns.map((b) => b.className)).toEqual(["y-chg-keep", "y-chg-row", "y-chg-row"]);
    btns[0]!.focus();
    host.querySelector(".y-changes")!.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(document.activeElement).toBe(btns[1]);
    btns[0]!.click();
    await vi.advanceTimersByTimeAsync(0);
    expect(externalMarkCount(c.view)).toBe(0);
    expect(store.count()).toBe(0);
    v.dispose();
  });

  it("source names never guess a client", () => {
    expect(sourceName({ kind: "external", op: null, client: null, at: 0 })).toBe("an external process");
    expect(sourceName({ kind: "git", op: null, client: null, at: 0 })).toBe("git pull");
    expect(sourceWhen(sock(), NOW - 120_000, NOW)).toBe("claude-code · 2 minutes ago");
    expect(sourceWhen(sock(), 0, NOW)).toBe("claude-code");
  });

  it("decorateChanged dots file rows (not folders) and the tooltip names the source", async () => {
    const store = new ChangesStore(deps([closed("a/old.md", sock({ at: NOW - 120_000 }))]));
    await store.refresh();
    const root = document.createElement("div");
    root.innerHTML =
      '<div data-path="a/old.md" data-dir="" class="y-tree-row"></div><div data-path="a" data-dir="1" class="y-tree-row"></div><div data-path="b.md" data-dir="" class="y-tree-row"></div>';
    decorateChanged(root, store.byPath(), NOW);
    const [file, dir, other] = [...root.children] as HTMLElement[];
    expect(file!.classList.contains("y-changed")).toBe(true);
    expect(file!.title).toBe("a/old.md — Changed by claude-code · 2 minutes ago");
    expect(dir!.classList.contains("y-changed")).toBe(false);
    expect(other!.classList.contains("y-changed")).toBe(false);
    // Seen: the dot goes.
    await store.keepAll("a/old.md");
    decorateChanged(root, store.byPath(), NOW);
    expect(file!.classList.contains("y-changed")).toBe(false);
    expect(file!.title).toBe("a/old.md");
  });
});

describe("toasts", () => {
  it("info toasts time out", () => {
    toast("hello");
    expect(document.querySelectorAll(".y-toast")).toHaveLength(1);
    vi.advanceTimersByTime(3100);
    expect(document.querySelectorAll(".y-toast")).toHaveLength(0);
  });

  it("error toasts stay 10 s with what happened and what to do, and dismiss with × or Esc", () => {
    toastError("Save failed: disk full", "Free some space.");
    vi.advanceTimersByTime(9_000);
    const el = document.querySelector(".y-toast-error")!;
    expect(el.querySelector(".y-toast-text")!.textContent).toBe("Save failed: disk full. Free some space.");
    el.querySelector<HTMLButtonElement>(".y-toast-close")!.click();
    expect(document.querySelector(".y-toast-error")).toBeNull();
    toastError("one");
    toastError("two");
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect([...document.querySelectorAll(".y-toast-text")].map((e) => e.textContent)).toEqual(["one"]);
    document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    expect(document.querySelector(".y-toast-error")).toBeNull();
  });
});

void tick;

describe("overwritten agent text (0.3, D92)", () => {
  it("is listed with Restore, which puts the agent's text back as a normal edit", async () => {
    const store = new ChangesStore({ changed: async () => ({ notes: [], indexing: false }), markSeen: async () => {} });
    store.start();
    const saved: SaveTransport = { save: async (_i, v): Promise<SaveResult> => ({ kind: "saved", version: v, hash: "hs" }) };
    const c = make("n.md", 1, "a\nb\n", saved);
    c.view.dispatch({ changes: { from: 2, insert: "x" } });
    changed(1, "h2", "a\nB\n", sock());
    [...c.banner.bar.querySelectorAll("button")].find((b) => b.textContent?.startsWith("Keep mine"))!.click();
    await vi.advanceTimersByTimeAsync(0);
    const view = new ChangesView({ store: () => store, open: () => {} });
    const el = document.body.appendChild(document.createElement("div"));
    view.mount(el);
    expect(el.textContent).toMatch(/overwritten/);
    expect(el.textContent).toMatch(/claude-code/);
    [...el.querySelectorAll("button")].find((b) => b.textContent === "Restore")!.click();
    expect(c.view.state.sliceDoc()).toBe("a\nB\n");
    expect(el.textContent).not.toMatch(/overwritten/);
    view.dispose();
    store.stop();
  });
});
