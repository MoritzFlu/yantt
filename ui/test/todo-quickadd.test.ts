// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { openQuickAdd } from "../src/todo/quickadd";
import { TodoStore } from "../src/todo/store";
import { commands, statusItems } from "../src/registry";
import { registerTodoCommands } from "../src/commands/todo";
import { keyTable, terminalKeyPolicy } from "../src/shell/keys";
import { setTodoStore } from "../src/todo/store";
import { renderStatusBar } from "../src/shell/statusbar";
import { FakeTodo, item } from "./support/todo-fake";

const tick = () => new Promise((r) => setTimeout(r, 0));
const flush = async () => {
  for (let i = 0; i < 6; i++) await tick();
};
const input = () => document.querySelector<HTMLInputElement>(".y-ta-input")!;
const type = async (v: string) => {
  input().value = v;
  input().dispatchEvent(new Event("input", { bubbles: true }));
  await flush();
};
const key = (k: string) => input().dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
const chips = () => [...document.querySelectorAll(".y-ta-chip")].map((c) => c.textContent);

let fake: FakeTodo;
let store: TodoStore;
beforeEach(async () => {
  document.body.innerHTML = "";
  localStorage.clear();
  fake = new FakeTodo([item({ text: "a", today: true })]);
  store = new TodoStore(fake);
  await store.refresh();
});
afterEach(() => store.stop());

describe("quick-add popover", () => {
  it("opens focused in the quick-input style, with the syntax hint", async () => {
    openQuickAdd({}, store);
    await flush();
    expect(document.activeElement).toBe(input());
    expect(document.querySelector(".y-ta")!.classList.contains("y-qi")).toBe(true);
    expect(document.querySelector(".y-ta-hint")!.textContent).toMatch(/@group.*status:x.*!date.*\^date/);
    expect(chips()).toEqual(["@inbox"]);
  });

  it("plain text goes to the inbox: Enter adds, toast, popover closes", async () => {
    openQuickAdd({}, store);
    await type("Ask Max");
    key("Enter");
    await flush();
    expect(fake.writes[0]).toMatchObject({ type: "todoAdd", data: { text: "Ask Max", group: "inbox", status: null, scheduled: null, due: null } });
    expect(document.querySelector(".y-toast")!.textContent).toBe("Added to Inbox");
    expect(document.querySelector(".y-ta")).toBeNull();
    expect(store.items.some((i) => i.text === "Ask Max")).toBe(true);
  });

  it("shows how the text was understood, with resolved dates", async () => {
    openQuickAdd({}, store);
    await type("Draft intro @paper status:waiting !tomorrow ^2026-12-03");
    expect(chips()).toEqual(["@paper", "status:waiting", "scheduled 2026-11-30", "due 2026-12-03"]);
    const status = document.querySelector<HTMLElement>(".y-task-status")!;
    expect(status.style.getPropertyValue("--chip")).toBe("var(--y-task-orange)");
    key("Enter");
    await flush();
    expect(fake.writes[0]).toMatchObject({ data: { text: "Draft intro", group: "paper", status: "waiting", scheduled: "2026-11-30", due: "2026-12-03" } });
    expect(document.querySelector(".y-toast")!.textContent).toBe("Added to Paper");
  });

  it("opened from a group: new tasks go there unless @group says otherwise", async () => {
    openQuickAdd({ group: "paper" }, store);
    await type("x");
    expect(chips()).toEqual(["@paper"]);
    await type("x @inbox");
    expect(chips()).toEqual(["@inbox"]);
  });

  it("a word after ! that is no date is flagged and blocks Enter; a backslash keeps it as text", async () => {
    openQuickAdd({}, store);
    await type("Call !someday");
    expect(chips()).toContain("!someday: not a date");
    key("Enter");
    await flush();
    expect(fake.writes).toHaveLength(0);
    await type("Call \\!important");
    expect(chips()).toEqual(["@inbox"]);
    key("Enter");
    await flush();
    expect(fake.writes[0]).toMatchObject({ data: { text: "Call !important", scheduled: null } });
  });

  it("an unknown @group is red and blocks Enter; Ctrl+Enter creates it explicitly", async () => {
    openQuickAdd({}, store);
    await type("Write intro @thesis");
    expect(chips()).toContain("@thesis: no such group");
    key("Enter");
    await flush();
    expect(fake.writes).toHaveLength(0);
    expect(document.querySelector(".y-toast")!.textContent).toMatch(/Ctrl\+Enter to create/);
    input().dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", ctrlKey: true, bubbles: true, cancelable: true }));
    await flush();
    expect(fake.writes[0]).toMatchObject({ type: "todoGroupCreate", data: { name: "thesis" } });
    expect(fake.writes.some((w) => w.type === "todoAdd" && w.data.group === "thesis" && w.data.text === "Write intro")).toBe(true);
  });

  it("@pa resolves a unique prefix; an unknown status word is red; #waiting still works with a hint; Tab completes", async () => {
    openQuickAdd({}, store);
    await type("x @pa");
    expect(chips()).toEqual(["@paper"]);
    await type("x status:wai");
    expect(chips()).toEqual(["@inbox", "status:waiting"]);
    await type("x status:later");
    expect(chips().join(" ")).toMatch(/status:later: no such status/);
    await type("x #waiting");
    expect(chips()).toEqual(["@inbox", "status:waiting", "#waiting is the old spelling: use status:waiting"]);
    await type("x @pa");
    key("Tab");
    expect(input().value).toBe("x @paper ");
  });

  it("two Enters in a row add once", async () => {
    openQuickAdd({}, store);
    await type("once");
    key("Enter");
    key("Enter");
    await flush();
    expect(fake.writes.filter((w) => w.type === "todoAdd")).toHaveLength(1);
  });

  it("after a failed add the next Enter works again", async () => {
    openQuickAdd({}, store);
    await type("retry");
    fake.failWith = { kind: "io", message: "io: disk full" };
    key("Enter");
    await flush();
    key("Enter");
    await flush();
    expect(fake.writes.filter((w) => w.type === "todoAdd")).toHaveLength(2);
  });

  it("a date-shaped word the core rejects blocks Enter and is flagged", async () => {
    openQuickAdd({}, store);
    await type("Call !2-30");
    expect(chips()).toContain("!2-30: not a date");
    key("Enter");
    await flush();
    expect(fake.writes).toHaveLength(0);
    expect(document.querySelector(".y-ta")).not.toBeNull();
  });

  it("empty text does nothing; Escape cancels without adding", async () => {
    openQuickAdd({}, store);
    key("Enter");
    await flush();
    expect(fake.writes).toHaveLength(0);
    expect(document.querySelector(".y-ta")).not.toBeNull();
    await type("never");
    key("Escape");
    expect(document.querySelector(".y-ta")).toBeNull();
    expect(fake.writes).toHaveLength(0);
  });

  it("a failed add keeps the text and says why", async () => {
    openQuickAdd({}, store);
    await type("keep me");
    fake.failWith = { kind: "io", message: "io: disk full" };
    key("Enter");
    await flush();
    expect(document.querySelector(".y-toast-error")!.textContent).toContain("disk full");
    expect(input().value).toBe("keep me");
  });
});

describe("commands and status pill", () => {
  beforeEach(() => {
    for (const id of ["tasks.add"]) commands.unregister(id);
    statusItems.unregister("todo.today");
    setTodoStore(store);
  });
  afterEach(() => setTodoStore(null));

  it("Ctrl+Alt+K is global (works from the terminal) and the palette has no Edit Statuses command (Settings has the table)", () => {
    registerTodoCommands();
    expect(keyTable().get("Ctrl+Alt+K")).toBe("tasks.add");
    expect(commands.get("tasks.add")).toMatchObject({ title: "Tasks: Add…", global: true });
    expect(commands.has("tasks.editStatuses")).toBe(false);
    const e = new KeyboardEvent("keydown", { key: "k", ctrlKey: true, altKey: true });
    expect(terminalKeyPolicy(e)).toBe("app");
  });

  it("the pill reads '3 today' and is hidden at zero", async () => {
    registerTodoCommands();
    fake.items.push(item({ text: "b", today: true, line: 8 }), item({ text: "c", today: true, line: 9 }), item({ text: "d", today: true, status: "done", category: "done", line: 10 }));
    await store.refresh();
    const pill = document.createElement("div");
    renderStatusBar(pill);
    const el = pill.querySelector<HTMLElement>('[data-id="todo.today"]')!;
    expect(el.textContent).toBe("3 today");
    expect(el.title).toMatch(/Click to open the Tasks tab/);
    fake.items = [];
    await store.refresh();
    renderStatusBar(pill);
    expect(pill.querySelector<HTMLElement>('[data-id="todo.today"]')!.hidden).toBe(true);
  });

  it("clicking the pill selects the Today filter", async () => {
    registerTodoCommands();
    store.setFilter("all");
    const pill = document.createElement("div");
    renderStatusBar(pill);
    pill.querySelector<HTMLElement>('[data-id="todo.today"]')!.click();
    expect(store.filter).toBe("today");
  });
});
