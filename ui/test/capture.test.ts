import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../src/registry";
import { BASE_TYPES, newDailyNote, newFromTemplate, openCaptureCard, registerCaptureCommands, todayLocal, type CaptureDeps } from "../src/commands/capture";
import { setInvoke } from "../src/ipc";
import { defaultCaptureDeps } from "../src/commands/capture";
import type { NoteSummary } from "../src/gen";

const tick = () => new Promise((r) => setTimeout(r, 0));
const N = (path: string, over: Partial<NoteSummary> = {}): NoteSummary => ({ path, title: path, type: null, topics: [], mtime: 0, ...over }) as NoteSummary;

function deps(over: Partial<CaptureDeps> = {}): CaptureDeps {
  return {
    facets: vi.fn(async () => ({ types: [{ name: "idea", count: 2 }, { name: "note", count: 1 }], topics: [{ name: "tsn", count: 3 }, { name: "satellites", count: 1 }], inbox: 0, indexing: false })),
    notes: vi.fn(async () => ({ notes: [], indexing: false })),
    capture: vi.fn(async () => "inbox/2026-11-27-x.md"),
    create: vi.fn(async (path: string) => path),
    open: vi.fn(),
    ...over,
  };
}
const q = <T extends HTMLElement>(s: string) => document.querySelector<T>(s)!;
const type = (el: HTMLInputElement, v: string) => {
  el.value = v;
  el.dispatchEvent(new Event("input", { bubbles: true }));
};
const key = (el: HTMLElement, k: string, init: KeyboardEventInit = {}) => el.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init }));
const toasts = () => [...document.querySelectorAll(".y-toast")].map((t) => t.textContent);

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("capture card", () => {
  it("offers base types plus facet types and requires a title", async () => {
    const d = deps();
    openCaptureCard(d);
    await tick();
    const opts = [...document.querySelectorAll<HTMLOptionElement>(".y-cc-type option")].map((o) => o.value);
    expect(opts).toEqual([...BASE_TYPES, "idea"]);
    key(q(".y-cc-title"), "Enter");
    expect(d.capture).not.toHaveBeenCalled();
    expect(q(".y-cc-title").classList.contains("y-cc-invalid")).toBe(true);
  });

  it("Enter captures with type and topic chips and stays on screen path (toast, closes)", async () => {
    const d = deps();
    openCaptureCard(d);
    await tick();
    type(q<HTMLInputElement>(".y-cc-title"), "  Sync notes ");
    q<HTMLSelectElement>(".y-cc-type").value = "meeting";
    const topic = q<HTMLInputElement>(".y-cc-topic");
    type(topic, "ts");
    expect([...document.querySelectorAll(".y-cc-sugg-row")].map((r) => r.textContent)).toEqual(["tsn"]);
    key(topic, "ArrowDown");
    key(topic, "Enter"); // picks the suggestion
    type(topic, "new-topic");
    key(topic, "Enter"); // adds a free-text chip, does not submit
    expect(d.capture).not.toHaveBeenCalled();
    expect([...document.querySelectorAll(".y-cc-chip")].map((c) => c.textContent)).toEqual(["tsn", "new-topic"]);
    key(topic, "Backspace");
    expect([...document.querySelectorAll(".y-cc-chip")].map((c) => c.textContent)).toEqual(["tsn"]);
    key(topic, "Enter"); // empty input: submits
    await tick();
    expect(d.capture).toHaveBeenCalledWith({ title: "Sync notes", type: "meeting", topics: ["tsn"] });
    expect(d.open).not.toHaveBeenCalled();
    expect(toasts()).toContain("Captured to inbox/2026-11-27-x.md");
    expect(document.querySelector(".y-cc")).toBeNull();
  });

  it("Ctrl+Enter captures and opens; Escape cancels", async () => {
    const d = deps();
    openCaptureCard(d);
    await tick();
    type(q<HTMLInputElement>(".y-cc-title"), "A");
    key(q(".y-cc-title"), "Enter", { ctrlKey: true });
    await tick();
    expect(d.open).toHaveBeenCalledWith("inbox/2026-11-27-x.md");
    openCaptureCard(d);
    key(q(".y-cc-title"), "Escape");
    expect(document.querySelector(".y-cc")).toBeNull();
  });

  it("keeps the card open and toasts when the capture fails", async () => {
    const d = deps({ capture: vi.fn(async () => Promise.reject(new Error("boom"))) });
    openCaptureCard(d);
    type(q<HTMLInputElement>(".y-cc-title"), "A");
    key(q(".y-cc-title"), "Enter");
    await tick();
    expect(toasts().some((t) => t?.includes("Could not capture the note: boom."))).toBe(true);
    expect(document.querySelector(".y-cc")).not.toBeNull();
  });

  it("registers the commands with Ctrl+Alt+N", () => {
    for (const c of commands.all()) commands.unregister(c.id);
    registerCaptureCommands(deps());
    expect(commands.get("notes.capture")!.keybinding).toBe("Ctrl+Alt+N");
    expect(commands.get("notes.newDaily")!.title).toBe("Notes: New Daily Note");
    expect(commands.get("notes.newFromTemplate")!.title).toBe("Notes: New from Template…");
  });
});

describe("daily note and templates", () => {
  it("opens an existing daily note without capturing", async () => {
    const today = todayLocal();
    const d = deps({ notes: vi.fn(async () => ({ notes: [N(`daily/${today}.md`)], indexing: false })) });
    await newDailyNote(d, today);
    expect(d.open).toHaveBeenCalledWith(`daily/${today}.md`);
    expect(d.capture).not.toHaveBeenCalled();
  });

  it("creates daily/<date>.md from the daily template when missing", async () => {
    const d = deps();
    await newDailyNote(d, "2026-11-27");
    expect(d.create).toHaveBeenCalledWith("daily/2026-11-27.md", "daily", "2026-11-27");
    expect(d.open).toHaveBeenCalledWith("daily/2026-11-27.md");
  });

  it("lists templates/ notes, asks for a title, captures with the template as type", async () => {
    const d = deps({ notes: vi.fn(async () => ({ notes: [N("templates/meeting.md"), N("a.md")], indexing: false })) });
    newFromTemplate(d, "2026-11-27");
    await tick();
    expect([...document.querySelectorAll(".y-qi-label")].map((l) => l.textContent)).toEqual(["meeting"]);
    key(q(".y-qi-input"), "Enter");
    await tick();
    const input = q<HTMLInputElement>(".y-qi-input");
    input.value = "Weekly";
    key(input, "Enter");
    await tick();
    expect(d.create).toHaveBeenCalledWith("inbox/2026-11-27-weekly.md", "meeting", "Weekly");
    expect(d.open).toHaveBeenCalledWith("inbox/2026-11-27-weekly.md");
  });

  it("default create dispatches Cmd createNote", async () => {
    const calls: unknown[] = [];
    setInvoke(async (_c, a) => {
      calls.push(a!.cmd);
      return { type: "created", data: { path: "daily/x.md", hash: "h" } };
    });
    expect(await defaultCaptureDeps.create("daily/x.md", "daily", null)).toBe("daily/x.md");
    expect(calls[0]).toEqual({ type: "createNote", data: { path: "daily/x.md", template: "daily", title: null } });
  });

  it("default capture dispatches Cmd capture and closes the document the core opened", async () => {
    const calls: { type: string; data?: unknown }[] = [];
    setInvoke(async (_c, a) => {
      const cmd = a!.cmd as { type: string; data?: unknown };
      calls.push(cmd);
      if (cmd.type === "capture") return { type: "opened", data: { id: 7, path: "inbox/x.md", text: "", meta: {}, hash: "h", recovery: null, seenText: null } };
      return { type: "ok" };
    });
    const path = await defaultCaptureDeps.capture({ title: "T", type: "note", topics: ["a"] });
    expect(path).toBe("inbox/x.md");
    expect(calls[0]).toEqual({ type: "capture", data: { title: "T", type: "note", topics: ["a"], body: null } });
    expect(calls[1]).toEqual({ type: "close", data: { id: 7 } });
  });
});
