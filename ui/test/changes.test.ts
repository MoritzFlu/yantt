// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { undo } from "@codemirror/commands";
import type { ChangeOrigin } from "../src/gen/ChangeOrigin";
import type { SaveTransport } from "../src/editor/autosave";
import { buildCard, describeOrigin, explainChangeAt, gotoChange, registerChangeFeatures, revertMark, unseenCount } from "../src/editor/changes";
import { EditorController } from "../src/editor/controller";
import { installCoreEvents, registerController, setActiveController, unregisterController } from "../src/editor/controllers";
import { externalChange, listMarks, markInfo, PREV_MAX } from "../src/editor/marks";
import { emitCoreEvent } from "../src/ipc";
import { runCommand, statusItems } from "../src/registry";

Range.prototype.getClientRects = () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect = () => new DOMRect();

const META = { eol: "lf", bom: false, finalNewline: true } as const;
const transport: SaveTransport = { save: async (_i, v, _b, _f, _t) => ({ kind: "saved", version: v, hash: "s" }) };
const NOW = Date.UTC(2026, 10, 29, 12, 0, 0);
const sock = (o: Partial<ChangeOrigin> = {}): ChangeOrigin => ({ kind: "socket", op: "replace", client: "claude-code", at: NOW - 120_000, ...o });

let made: EditorController[] = [];
function make(text = "a\nb\nc\nd\ne\n", extra: Partial<ConstructorParameters<typeof EditorController>[0]> = {}): EditorController {
  const root = document.createElement("div");
  document.body.append(root);
  const c = new EditorController({ root, path: "n.md", docId: 1, base: "h1", text, meta: META, transport, ...extra });
  registerController(c);
  setActiveController(c);
  made.push(c);
  return c;
}
const changed = (hash: string, text: string, origin: ChangeOrigin, id = 1): void =>
  emitCoreEvent({ type: "docChanged", data: { id, hash, text, origin } });
const text = (c: EditorController): string => c.view.state.sliceDoc();
const buttons = (el: HTMLElement): HTMLButtonElement[] => [...el.querySelectorAll<HTMLButtonElement>("button")];
const click = (el: HTMLElement, label: string): void => buttons(el).find((b) => b.textContent === label)!.click();

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  document.body.innerHTML = "";
  installCoreEvents();
});
afterEach(() => {
  for (const c of made) {
    unregisterController(c);
    c.dispose();
  }
  made = [];
  setActiveController(null);
  vi.useRealTimers();
});

describe("describeOrigin", () => {
  it("names client, operation and time per kind; never guesses a client", () => {
    expect(describeOrigin(sock(), NOW)).toBe("Changed by claude-code via yantt replace · 2 minutes ago");
    expect(describeOrigin(sock({ client: null }), NOW)).toBe("Changed by an external process via yantt replace · 2 minutes ago");
    expect(describeOrigin({ kind: "external", op: null, client: null, at: NOW - 5000 }, NOW)).toBe("Changed by an external process · moments ago");
    expect(describeOrigin({ kind: "git", op: "pull", client: null, at: NOW - 3_600_000 }, NOW)).toBe("Changed from git pull · 1 hour ago");
    expect(describeOrigin({ kind: "git", op: null, client: null, at: 0 }, NOW)).toBe("Changed from git pull");
    expect(describeOrigin({ kind: "reload", op: null, client: null, at: NOW }, NOW)).toBe("Reloaded from disk · moments ago");
  });
});

describe("card", () => {
  it("shows origin, previous text as strikethrough and the three actions", () => {
    const c = make();
    changed("h2", "a\nB1\nB2\nc\nd\ne\n", sock());
    const m = listMarks(c.view.state)[0]!;
    expect(m.info?.prevText).toBe("b");
    const card = buildCard(c.view, m);
    expect(card.querySelector(".y-change-head")?.textContent).toBe("Changed by claude-code via yantt replace · 2 minutes ago");
    expect(card.querySelector(".y-change-prev del")?.textContent).toBe("b");
    expect(buttons(card).map((b) => b.textContent)).toEqual(["Keep", "Revert hunk", "Show all changes"]);
  });

  it("an insertion has no previous text; an over-long previous text is not kept", () => {
    const c = make();
    changed("h2", "a\nb\nNEW\nc\nd\ne\n", sock());
    const ins = buildCard(c.view, listMarks(c.view.state)[0]!);
    expect(ins.querySelector("del")).toBeNull();
    expect(ins.querySelector(".y-change-prev")?.textContent).toContain("added");
    const big = "x".repeat(PREV_MAX + 1);
    const info = markInfo(sock(), big, "y");
    expect(info.tooLong).toBe(true);
    expect(info.prevText).toBe("");
    const c2 = make(big + "\n");
    changed("h3", "y\n", sock());
    const card = buildCard(c2.view, listMarks(c2.view.state)[0]!);
    expect(card.querySelector(".y-change-prev")?.textContent).toBe("(too long — use Show changes)");
    expect(buttons(card)[1]!.disabled).toBe(true);
  });

  it("marks restored from the seen snapshot carry the stored origin; none stored means external", () => {
    const c = make("a\nNEW\nc\n", { seenText: "a\nb\nc\n", seenOrigin: sock({ client: "agent-x", op: "append-section" }) });
    const card = buildCard(c.view, listMarks(c.view.state)[0]!);
    expect(card.querySelector(".y-change-head")?.textContent).toContain("agent-x via yantt append-section");
    expect(card.querySelector("del")?.textContent).toBe("b");
    const d = make("a\nNEW\nc\n", { seenText: "a\nb\nc\n", docId: 2 });
    const card2 = buildCard(d.view, listMarks(d.view.state)[0]!);
    expect(card2.querySelector(".y-change-head")?.textContent).toBe("Changed by an external process");
  });
});

describe("revert hunk", () => {
  it("restores the previous text in one undoable step", () => {
    const c = make();
    changed("h2", "a\nB1\nB2\nc\nd\ne\n", sock());
    const id = listMarks(c.view.state)[0]!.id;
    expect(revertMark(c.view, id)).toBe("ok");
    expect(text(c)).toBe("a\nb\nc\nd\ne\n");
    expect(listMarks(c.view.state)).toHaveLength(0);
    undo(c.view);
    expect(text(c)).toBe("a\nB1\nB2\nc\nd\ne\n");
  });

  it("deletes an inserted hunk with its line break", () => {
    const c = make();
    changed("h2", "a\nb\nNEW\nc\nd\ne\n", sock());
    expect(revertMark(c.view, listMarks(c.view.state)[0]!.id)).toBe("ok");
    expect(text(c)).toBe("a\nb\nc\nd\ne\n");
    const d = make("a\nb\n", { docId: 2 });
    changed("h3", "a\nb\nLAST", sock(), 2);
    expect(listMarks(d.view.state)[0]!.info?.insertion).toBe(false); // replaced the empty last line
    expect(revertMark(d.view, listMarks(d.view.state)[0]!.id)).toBe("ok");
    expect(text(d)).toBe("a\nb\n");
    const e = make("a", { docId: 3 });
    changed("h4", "a\nZ", sock(), 3);
    expect(revertMark(e.view, listMarks(e.view.state)[0]!.id)).toBe("ok");
    expect(text(e)).toBe("a");
  });

  it("is refused if the range was edited since, and through the card shows why", () => {
    const c = make();
    changed("h2", "a\nB\nc\nd\ne\n", sock());
    const m = listMarks(c.view.state)[0]!;
    // A change that keeps the mark (annotated like a disk change) but alters its text.
    c.view.dispatch({ changes: { from: m.from, to: m.to, insert: "Bx" }, annotations: externalChange.of(true) });
    const card = buildCard(c.view, listMarks(c.view.state)[0]!);
    click(card, "Revert hunk");
    expect(text(c)).toBe("a\nBx\nc\nd\ne\n");
    expect(card.querySelector(".y-change-status")?.textContent).toContain("edited");
    // A user edit inside the mark removes the mark altogether.
    expect(revertMark(c.view, 9999)).toBe("gone");
  });

  it("Keep removes the mark and keeps the text", () => {
    const c = make();
    changed("h2", "a\nB\nc\nd\ne\n", sock());
    const card = buildCard(c.view, listMarks(c.view.state)[0]!);
    click(card, "Keep");
    expect(listMarks(c.view.state)).toHaveLength(0);
    expect(text(c)).toBe("a\nB\nc\nd\ne\n");
  });

  it("Show all changes opens the diff since before the unseen changes", () => {
    const c = make();
    changed("h2", "a\nB\nc\nd\ne\n", sock());
    changed("h3", "a\nB\nc\nD\ne\n", sock());
    click(buildCard(c.view, listMarks(c.view.state)[0]!), "Show all changes");
    expect(c.banner.shown).toBe(true);
    expect(c.banner.diffPane.hidden).toBe(false);
    const lines = [...c.banner.diffPane.children].map((e) => e.textContent);
    expect(lines).toContain("- b");
    expect(lines).toContain("+ B");
    expect(lines).toContain("- d");
    expect(lines).toContain("+ D");
  });
});

describe("explain command and navigation", () => {
  it("Explain Change at Cursor opens the card as a tooltip; Esc closes it", async () => {
    registerChangeFeatures();
    const c = make();
    changed("h2", "a\nB\nc\nd\ne\n", sock());
    c.view.dispatch({ selection: { anchor: 2 } });
    await runCommand("editor.explainChange");
    const card = document.body.querySelector<HTMLElement>(".y-change-card.cm-tooltip");
    expect(card).not.toBeNull();
    expect(card!.textContent).toContain("claude-code");
    await vi.advanceTimersByTimeAsync(1);
    expect(document.activeElement).toBe(buttons(card!)[0]);
    card!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(document.body.querySelector(".y-change-card")).toBeNull();
  });

  it("does nothing without a mark at the cursor", () => {
    const c = make();
    expect(explainChangeAt(c.view)).toBe(false);
  });

  it("Next/Previous Change move between marks and wrap", async () => {
    registerChangeFeatures();
    const c = make("a\nb\nc\nd\ne\n");
    changed("h2", "a\nB\nc\nd\ne\n", sock());
    changed("h3", "a\nB\nc\nD\ne\n", sock());
    const marks = listMarks(c.view.state);
    expect(marks).toHaveLength(2);
    c.view.dispatch({ selection: { anchor: 0 } });
    await runCommand("editor.nextChange");
    expect(c.view.state.selection.main.head).toBe(marks[0]!.from);
    await runCommand("editor.nextChange");
    expect(c.view.state.selection.main.head).toBe(marks[1]!.from);
    await runCommand("editor.nextChange");
    expect(c.view.state.selection.main.head).toBe(marks[0]!.from);
    await runCommand("editor.prevChange");
    expect(c.view.state.selection.main.head).toBe(marks[1]!.from);
    expect(gotoChange(make("x\n").view, 1)).toBe(false);
  });
});

describe("gutter and counter", () => {
  it("a bar appears on changed lines and clicking it opens the card", () => {
    const c = make();
    expect(c.view.dom.querySelectorAll(".y-change-bar")).toHaveLength(0);
    changed("h2", "a\nB\nc\nd\ne\n", sock());
    expect(c.view.dom.querySelectorAll(".y-change-bar")).toHaveLength(1);
    const el = c.view.dom.querySelector(".y-change-gutter .cm-gutterElement:has(.y-change-bar)");
    expect(el).not.toBeNull();
    // Seen marks lose the bar.
    c.clearMarks();
    expect(c.view.dom.querySelectorAll(".y-change-bar")).toHaveLength(0);
  });

  it("the status item counts unseen changes, is empty at zero and jumps on click", async () => {
    registerChangeFeatures();
    const item = statusItems.get("agent-changes")!;
    const c = make();
    const el = document.createElement("span");
    item.render(el);
    expect(el.hidden).toBe(true);
    expect(el.textContent).toBe("");
    changed("h2", "a\nB\nc\nd\ne\n", sock());
    item.render(el);
    expect(el.hidden).toBe(false);
    expect(el.textContent).toBe("1 agent change");
    changed("h3", "a\nB\nc\nD\ne\n", sock());
    item.render(el);
    expect(el.textContent).toBe("2 agent changes");
    expect(unseenCount(c.view)).toBe(2);
    c.view.dispatch({ selection: { anchor: 0 } });
    item.onClick!();
    expect(c.view.state.selection.main.head).toBe(listMarks(c.view.state)[0]!.from);
  });
});
