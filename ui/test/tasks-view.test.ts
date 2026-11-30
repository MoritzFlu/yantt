// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { TasksView } from "../src/views/tasks";
import { TodoStore } from "../src/todo/store";
import { FakeTodo, item } from "./support/todo-fake";

const tick = () => new Promise((r) => setTimeout(r, 0));
const flush = async () => {
  for (let i = 0; i < 6; i++) await tick();
};

let fake: FakeTodo;
let store: TodoStore;
let view: TasksView;
let opened: Array<[string, { line: number }]>;
let added: Array<string | null>;
let host: HTMLElement;

const list = () => host.querySelector<HTMLElement>(".y-tasks-list")!;
const rows = () => [...host.querySelectorAll<HTMLElement>(".y-task-row")];
const texts = () => rows().map((r) => r.querySelector(".y-task-text")!.textContent);
const selected = () => host.querySelector<HTMLElement>(".y-task-selected .y-task-text")?.textContent;
const press = (k: string, init: KeyboardEventInit = {}) => {
  const t = (document.activeElement && host.contains(document.activeElement) ? document.activeElement : list()) as HTMLElement;
  t.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init }));
};

async function setup(items = defaultItems(), filter: "today" | "open" | "all" = "open"): Promise<void> {
  fake = new FakeTodo(items);
  store = new TodoStore(fake);
  store.filter = filter;
  opened = [];
  added = [];
  view = new TasksView({ store: () => store, open: (p, at) => opened.push([p, at]), add: (g) => added.push(g) });
  view.mount(host);
  await flush();
  list().focus();
}

const defaultItems = () => [
  item({ text: "Re-run gPTP", line: 3, group: "paper", path: "todos/paper.md", status: "in-progress", category: "active", today: true, scheduled: "2026-11-29" }),
  item({ text: "Ask Max", line: 4, group: "paper", path: "todos/paper.md", due: "2026-11-27", overdue: true, today: true }),
  item({ text: "Buy milk", line: 3 }),
  item({ text: "Order switches", line: 5, status: "done", category: "done" }),
];

beforeEach(() => {
  document.body.innerHTML = "";
  localStorage.clear();
  host = document.body.appendChild(document.createElement("div"));
});
afterEach(() => {
  view?.dispose();
  store?.stop();
});

describe("Tasks view rendering", () => {
  it("groups the open tasks, default group first, with counts", async () => {
    await setup();
    expect([...host.querySelectorAll(".y-task-secname")].map((x) => x.textContent)).toEqual(["Inbox", "Paper"]);
    expect(texts()).toEqual(["Buy milk", "Re-run gPTP", "Ask Max"]);
  });

  it("Today shows only the Today tasks; All adds the done ones, struck through", async () => {
    await setup(defaultItems(), "today");
    expect(texts()).toEqual(["Re-run gPTP", "Ask Max"]);
    host.querySelector<HTMLButtonElement>('[data-filter="all"]')!.click();
    expect(texts()).toContain("Order switches");
    expect(host.querySelector(".y-task-isdone")!.querySelector<HTMLInputElement>(".y-task-check")!.checked).toBe(true);
  });

  it("status chips take their colour from the task roles through the config", async () => {
    await setup();
    const chip = rows()[1]!.querySelector<HTMLElement>(".y-task-status")!;
    expect(chip.textContent).toBe("in-progress");
    expect(chip.style.getPropertyValue("--chip")).toBe("var(--y-task-blue)");
  });

  it("scheduled and due badges; overdue ones are flagged", async () => {
    await setup();
    const [s, d] = [rows()[1]!.querySelector(".y-task-scheduled")!, rows()[2]!.querySelector(".y-task-due")!];
    expect(s.textContent).toBe("today");
    expect(s.classList.contains("y-overdue")).toBe(false);
    expect(d.textContent).toBe("due 27 Nov");
    expect(d.classList.contains("y-overdue")).toBe(true);
    expect(d.getAttribute("aria-label")).toMatch(/overdue/);
  });

  it("the filter buttons and the group selector filter", async () => {
    await setup();
    const sel = host.querySelector<HTMLButtonElement>(".y-tasks-group")!;
    expect(sel.textContent).toBe("All groups ▾");
    sel.click();
    expect([...document.querySelectorAll(".y-menu-item")].map((x) => x.textContent)).toEqual(["All groups", "Inbox", "Paper", "New group…"]);
    document.querySelector<HTMLElement>('.y-menu-item[data-id="paper"]')!.click();
    expect(sel.isConnected).toBe(false);
    expect(host.querySelector(".y-tasks-group")!.textContent).toBe("Paper ▾");
    expect(texts()).toEqual(["Re-run gPTP", "Ask Max"]);
    expect(host.querySelector('[data-filter="open"]')!.getAttribute("aria-pressed")).toBe("true");
  });

  it("tasks from notes: read-only, with a source link, behind the toggle", async () => {
    await setup([...defaultItems(), item({ text: "note todo", noteTask: true, path: "notes/x.md", group: "notes/x.md", line: 12 })]);
    expect(texts()).not.toContain("note todo");
    host.querySelector<HTMLButtonElement>(".y-tasks-notes")!.click();
    await flush();
    const row = rows().find((r) => r.textContent!.includes("note todo"))!;
    expect(row.querySelector<HTMLInputElement>(".y-task-check")!.disabled).toBe(true);
    expect(row.querySelector(".y-task-status")).toBeNull();
    row.querySelector<HTMLButtonElement>(".y-task-src")!.click();
    expect(opened).toEqual([["notes/x.md", { line: 12 }]]);
    list().focus();
    press("ArrowDown");
    press("ArrowDown");
    press("ArrowDown");
    press(" ");
    expect(fake.writes).toHaveLength(0);
    expect(document.querySelector(".y-toast")!.textContent).toMatch(/read-only/);
  });
});

describe("empty states", () => {
  it("no tasks at all: explains quick add and offers the first task", async () => {
    await setup([]);
    expect(host.querySelector(".y-tasks-empty")!.textContent).toMatch(/Ctrl\+Alt\+K/);
    host.querySelector<HTMLButtonElement>(".y-tasks-empty .y-tasks-btn")!.click();
    expect(added).toEqual([null]);
  });
  it("Today empty: says so, hints at D and offers Show open", async () => {
    await setup([item({ text: "x" })], "today");
    expect(host.querySelector(".y-tasks-empty")!.textContent).toMatch(/Nothing scheduled for today/);
    host.querySelector<HTMLButtonElement>(".y-tasks-empty .y-tasks-btn")!.click();
    expect(store.filter).toBe("open");
  });
  it("everything done: Inbox zero", async () => {
    await setup([item({ text: "x", status: "done", category: "done" })], "open");
    expect(host.querySelector(".y-tasks-empty")!.textContent).toMatch(/Inbox zero/);
  });
  it("an empty group", async () => {
    await setup();
    store.setGroup("inbox");
    await flush();
    store.setGroup("paper");
    fake.items = fake.items.filter((i) => i.group !== "paper");
    await store.refresh();
    expect(host.querySelector(".y-tasks-empty")!.textContent).toMatch(/No tasks in Paper/);
  });
});

describe("keyboard", () => {
  it("arrows and j/k move the selection (Home/End jump), the list keeps the focus", async () => {
    await setup();
    expect(selected()).toBe("Buy milk");
    press("ArrowDown");
    expect(selected()).toBe("Re-run gPTP");
    press("j");
    expect(selected()).toBe("Ask Max");
    press("j");
    expect(selected()).toBe("Ask Max");
    press("k");
    expect(selected()).toBe("Re-run gPTP");
    press("Home");
    expect(selected()).toBe("Buy milk");
    press("End");
    expect(selected()).toBe("Ask Max");
    expect(document.activeElement).toBe(list());
    expect(list().getAttribute("aria-activedescendant")).toBe(host.querySelector(".y-task-selected")!.id);
  });

  it("Space toggles done; nothing stays selected when the row leaves the filter (D101)", async () => {
    await setup();
    press(" ");
    await flush();
    expect(fake.writes[0]).toMatchObject({ type: "todoSetStatus", data: { status: "done", target: { path: "todos/inbox.md", line: 3 } } });
    expect(texts()).toEqual(["Re-run gPTP", "Ask Max"]);
    expect(selected()).toBeUndefined();
    expect(host.querySelector(".y-tasks-movednote")).not.toBeNull();
    expect(document.querySelector(".y-toast-text")!.textContent).toBe("Done: Buy milk");
  });

  it("an editing key right after a task left the list acts on nothing; a navigation key selects the neighbour first", async () => {
    await setup();
    press(" ");
    await flush();
    const n = fake.writes.length;
    press("d");
    press(" ");
    press("]");
    press("Delete");
    await flush();
    expect(fake.writes).toHaveLength(n);
    expect(document.querySelector(".y-qi")).toBeNull();
    press("ArrowDown");
    expect(selected()).toBe("Re-run gPTP");
    expect(host.querySelector(".y-tasks-movednote")).toBeNull();
    press("d");
    await flush();
    expect(document.querySelector(".y-qi")).not.toBeNull();
  });

  it("the checkbox toggles too", async () => {
    await setup();
    rows()[0]!.querySelector<HTMLInputElement>(".y-task-check")!.click();
    await flush();
    expect(fake.writes[0]).toMatchObject({ data: { status: "done" } });
  });

  it("S opens a status menu under the task; the key labels pick", async () => {
    await setup();
    press("s");
    await flush();
    const menu = document.querySelector<HTMLElement>(".y-menu")!;
    const labels = [...menu.querySelectorAll(".y-menu-item")].map((x) => x.firstChild!.textContent);
    expect(labels).toEqual(["open", "in-progress", "waiting", "done"]);
    expect([...menu.querySelectorAll(".y-menu-accel")].map((x) => x.textContent)).toEqual(["o", "i", "w", "d"]);
    menu.dispatchEvent(new KeyboardEvent("keydown", { key: "w", bubbles: true, cancelable: true }));
    await flush();
    expect(fake.writes[0]).toMatchObject({ data: { status: "waiting" } });
    expect(document.querySelector(".y-menu")).toBeNull();
  });

  it("only non-default statuses get a chip", async () => {
    await setup();
    const chips = rows().map((r) => r.querySelector(".y-task-status")?.textContent ?? null);
    expect(chips).toEqual([null, "in-progress", null]);
  });

  it("done tasks sit at the end of their group", async () => {
    await setup(
      [item({ text: "A done", line: 3, status: "done", category: "done" }), item({ text: "B open", line: 4 }), item({ text: "C open", line: 5 })],
      "all",
    );
    expect(texts()).toEqual(["B open", "C open", "A done"]);
  });

  it("the sub-task badge expands the sub-tasks (also with the arrow keys)", async () => {
    await setup([item({ text: "Parent", line: 3, subtasks: [1, 2], subtaskItems: [[true, "one"], [false, "two"]] })]);
    expect(host.querySelector(".y-task-subs")).toBeNull();
    host.querySelector<HTMLButtonElement>(".y-task-sub")!.click();
    expect([...host.querySelectorAll(".y-task-subitem")].map((x) => x.textContent)).toEqual(["☑ one", "☐ two"]);
    press("ArrowLeft");
    expect(host.querySelector(".y-task-subs")).toBeNull();
    press("ArrowRight");
    expect(host.querySelectorAll(".y-task-subitem")).toHaveLength(2);
  });

  it("E accepts the capture grammar: text, status, date and group", async () => {
    await setup([item({ text: "Buy milk", line: 3 })]);
    press("e");
    const input = host.querySelector<HTMLInputElement>(".y-task-edit")!;
    input.value = "Buy oat milk status:waiting !tomorrow @paper";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await flush();
    expect(fake.writes.map((w) => w.type)).toEqual(["todoEdit", "todoSetStatus", "todoSchedule", "todoMove"]);
    expect(fake.writes[0]).toMatchObject({ data: { text: "Buy oat milk" } });
    expect(fake.writes[1]).toMatchObject({ data: { status: "waiting" } });
    expect(fake.writes[3]).toMatchObject({ data: { group: "paper" } });
  });

  it("E with an unknown @group writes nothing and keeps the text", async () => {
    await setup([item({ text: "Buy milk", line: 3 })]);
    press("e");
    const input = host.querySelector<HTMLInputElement>(".y-task-edit")!;
    input.value = "Buy milk @nobody";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await flush();
    expect(fake.writes).toEqual([]);
    expect(host.querySelector(".y-task-edit")).not.toBeNull();
  });

  it("] cycles to the next status", async () => {
    await setup();
    press("]");
    await flush();
    expect(fake.writes[0]).toMatchObject({ data: { status: "in-progress" } });
  });

  it("D asks for a date, shows the resolved date, and schedules the absolute date", async () => {
    await setup();
    press("d");
    await flush();
    const input = document.querySelector<HTMLInputElement>(".y-qi-input")!;
    expect(input.placeholder).toMatch(/today, tomorrow, mon, \+3d/);
    input.value = "+3d";
    input.dispatchEvent(new Event("input"));
    await flush();
    expect(document.querySelector(".y-qi-detail")!.textContent).toBe("Wed 2 Dec 2026");
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(fake.writes[0]).toMatchObject({ type: "todoSchedule", data: { scheduled: "2026-12-02", due: null } });
  });

  it("an unparsable date cannot be picked", async () => {
    await setup();
    press("d");
    await flush();
    const input = document.querySelector<HTMLInputElement>(".y-qi-input")!;
    input.value = "someday";
    input.dispatchEvent(new Event("input"));
    await flush();
    expect(document.querySelector(".y-qi-label")!.textContent).toBe("Not a date");
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(fake.writes).toHaveLength(0);
  });

  it("Shift+D sets the due date", async () => {
    await setup();
    press("D", { shiftKey: true });
    await flush();
    const input = document.querySelector<HTMLInputElement>(".y-qi-input")!;
    expect(input.placeholder).toMatch(/^Due/);
    input.value = "tomorrow";
    input.dispatchEvent(new Event("input"));
    await flush();
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(fake.writes[0]).toMatchObject({ data: { scheduled: null, due: "2026-11-30" } });
  });

  it("M moves to another group", async () => {
    await setup();
    press("m");
    await flush();
    expect([...document.querySelectorAll(".y-qi-label")].map((x) => x.textContent)).toEqual(["Paper"]);
    document.querySelector<HTMLInputElement>(".y-qi-input")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(fake.writes[0]).toMatchObject({ type: "todoMove", data: { group: "paper" } });
  });

  it("E edits in place: Enter commits, Escape cancels", async () => {
    await setup();
    press("e");
    const input = host.querySelector<HTMLInputElement>(".y-task-edit")!;
    expect(input.value).toBe("Buy milk");
    input.value = "Buy oat milk";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await flush();
    expect(fake.writes[0]).toMatchObject({ type: "todoEdit", data: { text: "Buy oat milk" } });
    expect(texts()[0]).toBe("Buy oat milk");
    press("e");
    host.querySelector<HTMLInputElement>(".y-task-edit")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(host.querySelector(".y-task-edit")).toBeNull();
    expect(fake.writes).toHaveLength(1);
  });

  it("an index refresh during an edit does not throw the input away", async () => {
    await setup();
    press("e");
    await store.refresh();
    expect(host.querySelector(".y-task-edit")).not.toBeNull();
  });

  it("Delete removes and offers Undo", async () => {
    await setup();
    press("Delete");
    await flush();
    expect(fake.writes[0]).toMatchObject({ type: "todoDelete" });
    expect(texts()).not.toContain("Buy milk");
    expect(selected()).toBeUndefined();
    expect(document.querySelector(".y-toast-action")!.textContent).toBe("Undo");
  });

  it("N adds in the current group, Enter opens the file at the line, 1/2/3 switch the filter", async () => {
    await setup();
    press("ArrowDown");
    press("n");
    expect(added).toEqual(["paper"]);
    press("Enter");
    expect(opened).toEqual([["todos/paper.md", { line: 3 }]]);
    press("3");
    expect(store.filter).toBe("all");
    press("1");
    expect(store.filter).toBe("today");
  });

  it("keys on the header buttons do not trigger row shortcuts", async () => {
    await setup();
    const b = host.querySelector<HTMLButtonElement>(".y-tasks-group")!;
    b.focus();
    b.dispatchEvent(new KeyboardEvent("keydown", { key: "d", bubbles: true }));
    await flush();
    expect(document.querySelector(".y-qi")).toBeNull();
  });
});

describe("scope", () => {
  it("the Tasks tab is vault-wide: no note header above the list", async () => {
    await setup();
    expect(host.querySelector('[data-role="context-header"]')).toBeNull();
  });
});

describe("context menu", () => {
  it("opens with the Menu key and offers the same actions", async () => {
    await setup();
    press("ContextMenu");
    const labels = [...document.querySelectorAll(".y-menu-item")].map((x) => x.textContent);
    expect(labels).toEqual(["Mark done", "Status…", "Schedule…", "Due date…", "Move to group…", "Edit text", "Open in editor", "Delete"]);
    document.querySelector<HTMLElement>('[data-id="done"]')!.click();
    await flush();
    expect(fake.writes[0]).toMatchObject({ data: { status: "done" } });
  });

  it("right-click selects the row; note tasks only offer Open", async () => {
    await setup([item({ text: "n", noteTask: true, path: "n.md", group: "n.md", line: 2 })]);
    store.setShowNotes(true);
    await flush();
    rows()[0]!.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }));
    expect([...document.querySelectorAll(".y-menu-item")].map((x) => x.textContent)).toEqual(["Open in editor"]);
  });
});

describe("refresh", () => {
  it("follows the store (external changes of the files)", async () => {
    await setup();
    fake.items.push(item({ text: "from an agent", line: 9 }));
    await store.refresh();
    expect(texts()).toContain("from an agent");
  });
});
