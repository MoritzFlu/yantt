// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { undo } from "@codemirror/commands";
import type { SaveResult, SaveTransport } from "../src/editor/autosave";
import type { EditorController } from "../src/editor/controller";
import { lineHunks, merge3 } from "../src/editor/diff";
import { listMarks } from "../src/editor/marks";
import { emitCoreEvent } from "../src/ipc";
import { btn, EditorFixture } from "./support/editor-fixture";

const L = (s: string): string[] => s.split("\n");

describe("lineHunks", () => {
  it("finds separate runs", () => {
    expect(lineHunks(L("a\nb\nc\nd\ne"), L("a\nB\nc\nd\nE\nf"))).toEqual([
      { aFrom: 1, aTo: 2, bFrom: 1, bTo: 2 },
      { aFrom: 4, aTo: 5, bFrom: 4, bTo: 6 },
    ]);
    expect(lineHunks(L("a\nb"), L("a\nb"))).toEqual([]);
  });
});

describe("merge3", () => {
  const m = (b: string, mine: string, theirs: string) => merge3(L(b), L(mine), L(theirs));

  it("applies the other side's hunks to mine when they do not touch", () => {
    const r = m("a\nb\nc\nd\ne", "a\nB\nc\nd\ne", "a\nb\nc\nD\ne");
    expect(r).toMatchObject({ ok: true, merged: L("a\nB\nc\nD\ne") });
  });

  it("handles insertions and deletions on both sides", () => {
    const r = m("a\nb\nc\nd\ne", "x\na\nb\nc\nd\ne", "a\nb\nd\ne\nf");
    expect(r).toMatchObject({ ok: true, merged: L("x\na\nb\nd\ne\nf") });
  });

  it("refuses overlapping and same-point changes", () => {
    expect(m("a\nb\nc", "a\nX\nc", "a\nY\nc").ok).toBe(false);
    expect(m("a\nb\nc", "a\nx\nb\nc", "a\ny\nb\nc").ok).toBe(false);
    expect(m("a\nb\nc", "a\nb\nc\nx", "a\nb\nc\ny").ok).toBe(false);
    expect(m("a\nb\nc", "a\nc", "a\nB\nc").ok).toBe(false);
  });

  it("takes an identical change of both sides once", () => {
    expect(m("a\nb\nc", "a\nB\nc", "a\nB\nc")).toMatchObject({ ok: true, merged: L("a\nB\nc") });
  });

  it("an insertion next to a changed line merges in order", () => {
    // theirs changes line 1, mine inserts after it
    expect(m("a\nb\nc", "a\nb\nnew\nc", "a\nB\nc")).toMatchObject({ ok: true, merged: L("a\nB\nnew\nc") });
    // mine changes line 1, theirs inserts before the next
    expect(m("a\nb\nc", "a\nB\nc", "a\nb\nnew\nc")).toMatchObject({ ok: true, merged: L("a\nB\nnew\nc") });
  });

  // Property: a merge either refuses or keeps every line either side wrote and drops nothing
  // of what both sides kept (the invariant: no hunk of either side is lost).
  it("never loses a line of either side (random edits)", () => {
    let seed = 12345;
    const rnd = (n: number): number => {
      seed = (seed * 1103515245 + 12345) & 0x7fffffff;
      return seed % n;
    };
    const edit = (lines: string[], tag: string): string[] => {
      const out = [...lines];
      for (let k = rnd(4); k >= 0; k--) {
        const at = rnd(out.length + 1);
        const kind = rnd(3);
        if (kind === 0) out.splice(at, 0, `${tag}${k}${rnd(100)}`);
        else if (kind === 1 && out.length > 1) out.splice(Math.min(at, out.length - 1), 1);
        else if (out.length) out[Math.min(at, out.length - 1)] = `${tag}!${rnd(100)}`;
      }
      return out;
    };
    let merged = 0;
    for (let i = 0; i < 3000; i++) {
      const base = Array.from({ length: 3 + rnd(12) }, (_, k) => `b${k}`);
      const mine = edit(base, "m");
      const theirs = edit(base, "t");
      const r = merge3(base, mine, theirs);
      if (!r.ok) continue;
      merged++;
      for (const line of [...mine, ...theirs]) {
        if (!base.includes(line)) expect(r.merged, `${JSON.stringify({ base, mine, theirs })}`).toContain(line);
      }
      // a base line that either side kept and neither deleted survives
      for (const line of base) {
        if (mine.includes(line) && theirs.includes(line)) expect(r.merged).toContain(line);
      }
      // order inside each side is preserved
      for (const side of [mine, theirs]) {
        const own = side.filter((x) => !base.includes(x));
        expect(r.merged.filter((x) => own.includes(x))).toEqual(own);
      }
    }
    expect(merged).toBeGreaterThan(300);
  });
});

interface Call {
  version: number;
  base: string;
  force: boolean;
  text: string;
}
function fakeTransport() {
  const calls: Call[] = [];
  const transport: SaveTransport = {
    async save(_id, version, base, force, text): Promise<SaveResult> {
      calls.push({ version, base, force, text });
      return { kind: "saved", version, hash: `saved${calls.length}` };
    },
  };
  return { transport, calls };
}
const fx = new EditorFixture();
const docText = (c: EditorController): string => c.view.state.sliceDoc();
const AGENT = { kind: "socket", op: "replace", client: "claude-code", at: 1000 } as const;
const changed = (id: number, hash: string, text: string | null): void => emitCoreEvent({ type: "docChanged", data: { id, hash, text, origin: AGENT } });
const toasts = (): string => [...document.querySelectorAll(".y-toast")].map((t) => t.textContent).join("|");
const BASE = "t\na\nb\nc\nd\ne\nf\n";

beforeEach(async () => {
  vi.useFakeTimers();
  document.body.innerHTML = "";
  const { installCoreEvents } = await import("../src/editor/controllers");
  installCoreEvents();
});
afterEach(() => {
  fx.disposeAll();
  vi.useRealTimers();
});

describe("2.12 automatic merge of non-overlapping edits", () => {
  it("merges the agent's hunks into the unsaved text, marks only them and saves the merge on the new base", async () => {
    const f = fakeTransport();
    const c = fx.make({ docId: 1, text: BASE, transport: f.transport });
    c.view.dispatch({ changes: { from: 2, insert: "USER " } }); // "USER a"
    changed(1, "h2", "t\na\nB\nc\nd\nE\nf\n");
    expect(c.banner.shown).toBe(false);
    expect(docText(c)).toBe("t\nUSER a\nB\nc\nd\nE\nf\n");
    expect(c.base).toBe("h2");
    expect(toasts()).toMatch(/Merged claude-code's change into your edits/);
    const marks = listMarks(c.view.state);
    expect(marks.map((m) => docText(c).slice(m.from, m.to))).toEqual(["B", "E"]);
    expect(marks.every((m) => m.info?.origin.client === "claude-code")).toBe(true);
    await vi.advanceTimersByTimeAsync(2000);
    expect(f.calls).toHaveLength(1);
    expect(f.calls[0]).toMatchObject({ base: "h2", force: false, text: "t\nUSER a\nB\nc\nd\nE\nf\n" });
  });

  it("undo of the merge goes back to the user's own text only", () => {
    const c = fx.make({ docId: 1, text: BASE, transport: fakeTransport().transport });
    c.view.dispatch({ changes: { from: 2, insert: "USER " } });
    changed(1, "h2", "t\na\nb\nc\nd\ne\nf\nnew\n");
    expect(docText(c)).toBe("t\nUSER a\nb\nc\nd\ne\nf\nnew\n");
    undo(c.view);
    expect(docText(c)).toBe("t\nUSER a\nb\nc\nd\ne\nf\n");
  });

  it("a second agent change merges against the first merge's disk text", () => {
    const c = fx.make({ docId: 1, text: BASE, transport: fakeTransport().transport });
    c.view.dispatch({ changes: { from: 2, insert: "USER " } });
    changed(1, "h2", "t\na\nB\nc\nd\ne\nf\n");
    changed(1, "h3", "t\na\nB\nc\nd\nE\nf\n");
    expect(c.banner.shown).toBe(false);
    expect(docText(c)).toBe("t\nUSER a\nB\nc\nd\nE\nf\n");
    expect(c.base).toBe("h3");
  });

  it("overlapping edits still show the banner with a legend naming both sides, and lose nothing", () => {
    const c = fx.make({ docId: 1, text: BASE, transport: fakeTransport().transport });
    c.view.dispatch({ changes: { from: 2, insert: "USER " } }); // line "a"
    changed(1, "h2", "t\nAGENT\nb\nc\nd\ne\nf\n");
    expect(c.bannerKind).toBe("conflict");
    expect(docText(c)).toBe("t\nUSER a\nb\nc\nd\ne\nf\n"); // mine untouched
    expect(c.diskText).toBe("t\nAGENT\nb\nc\nd\ne\nf\n"); // disk text kept for Reload / copy
    btn(c, "Show changes").click();
    const legend = c.banner.diffPane.querySelector(".y-diff-legend")!;
    expect(legend.textContent).toContain("your unsaved text");
    expect(legend.textContent).toContain("claude-code's version on disk");
    expect(c.banner.bar.querySelector(".y-banner-hint")!.textContent).toMatch(/Ctrl\+Z/);
  });

  it("a refused save whose disk text does not overlap merges instead of showing a banner", async () => {
    const calls: Call[] = [];
    let n = 0;
    const transport: SaveTransport = {
      async save(_id, version, base, force, text): Promise<SaveResult> {
        calls.push({ version, base, force, text });
        if (n++ === 0) return { kind: "conflict", disk: "h2", diskText: "t\na\nb\nc\nd\ne\nF\n", origin: AGENT };
        return { kind: "saved", version, hash: "saved" };
      },
    };
    const c = fx.make({ docId: 1, text: BASE, transport });
    c.view.dispatch({ changes: { from: 2, insert: "USER " } });
    await vi.advanceTimersByTimeAsync(1100);
    expect(c.banner.shown).toBe(false);
    expect(docText(c)).toBe("t\nUSER a\nb\nc\nd\ne\nF\n");
    await vi.advanceTimersByTimeAsync(2000);
    expect(calls).toHaveLength(2);
    expect(calls[1]).toMatchObject({ base: "h2", text: "t\nUSER a\nb\nc\nd\ne\nF\n", force: false });
  });

  it("Reload after an overlap marks each of the agent's hunks and nothing of the user's text", () => {
    const c = fx.make({ docId: 1, text: BASE, transport: fakeTransport().transport });
    c.view.dispatch({ changes: { from: 2, insert: "USER " } });
    changed(1, "h2", "t\nAGENT\nb\nc\nd\nE\nf\n");
    btn(c, "Reload").click();
    expect(docText(c)).toBe("t\nAGENT\nb\nc\nd\nE\nf\n");
    expect(listMarks(c.view.state).map((m) => docText(c).slice(m.from, m.to))).toEqual(["AGENT", "E"]);
  });
});
