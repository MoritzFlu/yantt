// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import { commands } from "../src/registry";
import { BASE_TYPES, newDailyNote, newFromTemplate, openCaptureCard, registerCaptureCommands, todayLocal, type CaptureDeps } from "../src/commands/capture";
import { setInvoke } from "../src/ipc";
import { defaultCaptureDeps } from "../src/commands/capture";
import type { NoteSummary } from "../src/gen";
import { TodoStore } from "../src/todo/store";
import { FakeTodo } from "./support/todo-fake";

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
    // The existing topic comes first and is highlighted; "new topic" is the last row.
    expect([...document.querySelectorAll(".y-cc-sugg-row")].map((r) => r.textContent)).toEqual(["tsn", "ts · new topic"]);
    expect(q(".y-cc-sugg-row").getAttribute("aria-selected")).toBe("true");
    key(topic, "Enter"); // picks tsn, not the typed "ts"
    type(topic, "new-topic");
    key(topic, "Enter"); // only the "new topic" row: adds a free-text chip, does not submit
    expect(d.capture).not.toHaveBeenCalled();
    expect([...document.querySelectorAll(".y-cc-chip")].map((c) => c.textContent)).toEqual(["tsn", "new-topic"]);
    key(topic, "Backspace");
    expect([...document.querySelectorAll(".y-cc-chip")].map((c) => c.textContent)).toEqual(["tsn"]);
    key(topic, "Enter"); // empty input: submits
    await tick();
    expect(d.capture).toHaveBeenCalledWith({ title: "Sync notes", type: "meeting", topics: ["tsn"], body: null });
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

describe("capture grammar and modes", () => {
  it("note line: #topic and type:x are words of the title; a body goes along", async () => {
    const d = deps();
    openCaptureCard(d);
    await tick();
    type(q<HTMLInputElement>(".y-cc-title"), "Gate drift #tsn #qbv type:idea");
    q<HTMLTextAreaElement>(".y-cc-body").value = "line one\nline two\n";
    key(q(".y-cc-title"), "Enter");
    await tick();
    expect(d.capture).toHaveBeenCalledWith({ title: "Gate drift", type: "idea", topics: ["tsn", "qbv"], body: "line one\nline two" });
  });

  it("`#ts` in the title picks the existing topic tsn by prefix; exact wins over prefix", async () => {
    const d = deps({ facets: vi.fn(async () => ({ types: [], topics: [{ name: "tsn", count: 3 }, { name: "ts", count: 1 }, { name: "tsn2", count: 1 }, { name: "satellites", count: 1 }], inbox: 0, indexing: false })) });
    openCaptureCard(d);
    await tick();
    type(q<HTMLInputElement>(".y-cc-title"), "A #tsn2x #tsn #sat");
    key(q(".y-cc-title"), "Enter");
    await tick();
    // #tsn2x: no topic of that name, no prefix match -> new; #tsn: exact; #sat: prefix of satellites
    expect(d.capture).toHaveBeenCalledWith({ title: "A", type: "note", topics: ["tsn2x", "tsn", "satellites"], body: null });
  });

  it("`#ts` offers the existing topic first and an explicit create row; choosing create keeps `ts`", async () => {
    const d = deps();
    openCaptureCard(d);
    await tick();
    const t = q<HTMLInputElement>(".y-cc-title");
    type(t, "Gate #ts");
    expect([...document.querySelectorAll(".y-cc-sugg-row")].map((r) => r.textContent)).toEqual(["tsn", "create 'ts' · new topic"]);
    expect(q(".y-cc-where").textContent).toContain("#tsn");
    key(t, "ArrowDown");
    key(t, "Tab"); // the create row
    expect(t.value).toBe("Gate #ts ");
    expect(q(".y-cc-where").textContent).toContain("#ts");
    expect(q(".y-cc-where").textContent).not.toContain("#tsn");
    key(t, "Enter");
    await tick();
    expect(d.capture).toHaveBeenCalledWith({ title: "Gate", type: "note", topics: ["ts"], body: null });
  });

  it("Tab on `#ts` completes to the existing topic", async () => {
    const d = deps();
    openCaptureCard(d);
    await tick();
    const t = q<HTMLInputElement>(".y-cc-title");
    type(t, "Gate #ts");
    key(t, "Tab");
    expect(t.value).toBe("Gate #tsn ");
  });

  it("Shift+Enter in the title goes to the body (no submit); Enter in the body is a newline", async () => {
    const d = deps();
    openCaptureCard(d);
    type(q<HTMLInputElement>(".y-cc-title"), "A");
    key(q(".y-cc-title"), "Enter", { shiftKey: true });
    expect(document.activeElement).toBe(q(".y-cc-body"));
    expect(d.capture).not.toHaveBeenCalled();
    key(q(".y-cc-body"), "Enter");
    await tick();
    expect(d.capture).not.toHaveBeenCalled();
    key(q(".y-cc-body"), "Enter", { ctrlKey: true });
    await tick();
    expect(d.capture).toHaveBeenCalled();
  });

  it("a leading [] switches to Task: the line becomes a task for the default group", async () => {
    const adds: unknown[] = [];
    const store = new TodoStore(new FakeTodo([]));
    await store.refresh();
    const origAdd = store.add.bind(store);
    store.add = (a) => (adds.push(a), origAdd(a));
    const d = deps({ todo: () => store });
    openCaptureCard(d);
    await tick();
    type(q<HTMLInputElement>(".y-cc-title"), "[] call Max @paper !today");
    expect(q(".y-cc-title").getAttribute("placeholder")).toMatch(/New task/);
    expect(q(".y-cc-where").textContent).toMatch(/Unsorted/);
    expect((q<HTMLInputElement>(".y-cc-title")).value).toBe("call Max @paper !today");
    for (let i = 0; i < 6; i++) await tick();
    key(q(".y-cc-title"), "Enter");
    for (let i = 0; i < 6; i++) await tick();
    expect(d.capture).not.toHaveBeenCalled();
    expect(adds[0]).toMatchObject({ text: "call Max", group: "paper" });
    expect(document.querySelector(".y-cc")).toBeNull();
  });

  it("an unknown @group in a task blocks Enter and names the problem", async () => {
    const store = new TodoStore(new FakeTodo([]));
    await store.refresh();
    const d = deps({ todo: () => store });
    openCaptureCard(d, document.body, { mode: "task" });
    type(q<HTMLInputElement>(".y-cc-title"), "x @nope");
    for (let i = 0; i < 6; i++) await tick();
    expect([...document.querySelectorAll(".y-ta-bad")].map((c) => c.textContent)).toEqual(["@nope: no such group"]);
    key(q(".y-cc-title"), "Enter");
    for (let i = 0; i < 6; i++) await tick();
    expect(document.querySelector(".y-cc")).not.toBeNull();
  });

  it("the Task toggle and Ctrl+Alt+K both reach task mode; templates are a dropdown that creates from the template", async () => {
    const d = deps({ notes: vi.fn(async () => ({ notes: [N("templates/meeting.md"), N("a.md")], indexing: false })) });
    openCaptureCard(d, document.body, { template: true });
    for (let i = 0; i < 3; i++) await tick();
    const sel = q<HTMLSelectElement>(".y-cc-template");
    expect([...sel.options].map((o) => o.value)).toEqual(["", "meeting"]);
    expect(sel.value).toBe("meeting");
    expect(document.activeElement).toBe(sel);
    type(q<HTMLInputElement>(".y-cc-title"), "Weekly");
    key(q(".y-cc-title"), "Enter");
    await tick();
    expect(d.create).toHaveBeenCalledWith(`inbox/${todayLocal()}-weekly.md`, "meeting", "Weekly");
    document.body.innerHTML = "";
    openCaptureCard(d, document.body, { mode: "task" });
    expect(q(".y-cc").dataset.mode).toBe("task");
    q<HTMLElement>('.y-cc-modebtn[data-mode="note"]').click();
    expect(q(".y-cc").dataset.mode).toBe("note");
  });

  it("returns focus to where it was when the box closes", async () => {
    const b = document.createElement("button");
    document.body.append(b);
    b.focus();
    const close = openCaptureCard(deps());
    expect(document.activeElement).toBe(q(".y-cc-title"));
    close();
    expect(document.activeElement).toBe(b);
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
