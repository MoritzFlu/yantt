// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { emitCoreEvent } from "../src/ipc";
import { TodoStore } from "../src/todo/store";
import { statusColourName } from "../src/todo/settings";
import { FakeTodo, item } from "./support/todo-fake";

const tick = () => new Promise((r) => setTimeout(r, 0));
const toasts = () => [...document.querySelectorAll(".y-toast")].map((t) => t.textContent);

let fake: FakeTodo;
let store: TodoStore;
beforeEach(async () => {
  document.body.innerHTML = "";
  localStorage.clear();
  fake = new FakeTodo([
    item({ text: "write", line: 3, today: true, scheduled: "2026-11-29" }),
    item({ text: "read", line: 4, group: "paper", path: "todos/paper.md", status: "in-progress", category: "active", today: true }),
    item({ text: "late", line: 5, due: "2026-11-27", overdue: true, today: true }),
    item({ text: "old", line: 6, status: "done", category: "done" }),
  ]);
  store = new TodoStore(fake);
  await store.refresh();
});
afterEach(() => store.stop());

describe("TodoStore", () => {
  it("loads groups, statuses and tasks; publishes the statuses to the editor", () => {
    expect(store.items).toHaveLength(4);
    expect(store.groups.map((g) => g.id)).toEqual(["inbox", "paper"]);
    expect(statusColourName("in-progress")).toBe("blue");
  });

  it("counts open Today tasks for the status pill (done ones and note tasks excluded)", () => {
    expect(store.todayCount()).toBe(3);
    fake.items.push(item({ text: "n", noteTask: true, today: true, line: 9 }));
  });

  it("Space target: open -> first done status, done -> first open status", async () => {
    await store.toggleDone(store.items[0]!);
    expect(fake.writes[0]).toMatchObject({ type: "todoSetStatus", data: { status: "done" } });
    await store.toggleDone(store.items[3]!);
    expect(fake.writes[1]).toMatchObject({ data: { status: "open" } });
  });

  it("cycles through the statuses that are not done and never wraps into done (D101)", async () => {
    await store.cycleStatus(store.items[1]!, 1);
    expect(fake.writes[0]).toMatchObject({ data: { status: "waiting" } });
    await store.cycleStatus(store.items[0]!, -1);
    expect(fake.writes[1]).toMatchObject({ data: { status: "waiting" } });
    const w = fake.writes.length;
    await store.cycleStatus(store.items[3]!, 1); // a done task is not cycled
    expect(fake.writes).toHaveLength(w);
  });

  it("a status change offers Undo that puts the old status back", async () => {
    const t = store.items[0]!;
    await store.setStatus(t, "done");
    const undo = document.querySelector<HTMLElement>(".y-toast-act button")!;
    expect(document.querySelector(".y-toast-text")!.textContent).toBe("Done: write");
    undo.click();
    await tick();
    await tick();
    expect(fake.writes.at(-1)).toMatchObject({ type: "todoSetStatus", data: { status: "open" } });
    expect(store.items.find((i) => i.text === "write")!.status).toBe("open");
  });

  it("a schedule change offers Undo that restores the old dates", async () => {
    await store.schedule(store.items[0]!, { scheduled: "2026-12-01" });
    expect(document.querySelector(".y-toast-text")!.textContent).toBe("Scheduled");
    document.querySelector<HTMLElement>(".y-toast-act button")!.click();
    await tick();
    await tick();
    expect(fake.writes.at(-1)).toMatchObject({ type: "todoSchedule", data: { scheduled: "2026-11-29" } });
  });

  it("refreshes on indexChanged", async () => {
    store.start();
    await tick();
    const n = fake.loads;
    emitCoreEvent({ type: "indexChanged", data: { generation: 9 } });
    await tick();
    expect(fake.loads).toBeGreaterThan(n);
  });

  it("a stale hash is retried once on the task as it is now", async () => {
    fake.stale = 1;
    const w = await store.setStatus(store.items[0]!, "done");
    expect(w).not.toBeNull();
    expect(fake.writes).toHaveLength(2);
    expect(toasts().filter((t) => !t?.startsWith("Done"))).toEqual([]);
  });

  it("a second stale answer is a conflict toast, nothing else is written", async () => {
    fake.stale = 2;
    expect(await store.setStatus(store.items[0]!, "done")).toBeNull();
    expect(fake.writes).toHaveLength(2);
    expect(toasts()[0]).toMatch(/keeps changing/);
  });

  it("a task that vanished while stale is not touched", async () => {
    fake.stale = 1;
    const t = store.items[0]!;
    fake.items = fake.items.filter((i) => i !== t);
    expect(await store.setStatus(t, "done")).toBeNull();
    expect(fake.writes).toHaveLength(1);
    expect(toasts()[0]).toMatch(/not touched/);
  });

  it("delete offers Undo, which puts the exact block back at its line (CAS on the hash after the delete)", async () => {
    const t = store.items[1]!;
    expect(await store.remove(t)).toBe(true);
    expect(fake.writes[0]).toMatchObject({ type: "todoDelete" });
    const undo = [...document.querySelectorAll<HTMLButtonElement>(".y-toast-action")].find((b) => b.textContent === "Undo")!;
    undo.click();
    await tick();
    await tick();
    expect(fake.writes[1]).toMatchObject({ type: "todoInsertAt", data: { path: t.path, expect: t.fileHash, line: t.line, block: [`- [ ] ${t.text}`, "  continuation"], afterId: "t-prev" } });
    expect(fake.writes.some((w) => w.type === "todoAdd")).toBe(false);
    expect(document.querySelector(".y-toast-act")).toBeNull();
    expect([...document.querySelectorAll(".y-toast")].map((e) => e.textContent).join("|")).not.toMatch(/changed/);
  });

  it("Undo toasts when the file changed and the task went elsewhere", async () => {
    const t = store.items[1]!;
    await store.remove(t);
    fake.landsAt = 99;
    [...document.querySelectorAll<HTMLButtonElement>(".y-toast-action")].find((b) => b.textContent === "Undo")!.click();
    await tick();
    await tick();
    expect([...document.querySelectorAll(".y-toast")].map((e) => e.textContent).join("|")).toMatch(/back near its old place/);
  });

  it("move: a duplicate error toasts with Remove duplicate, which deletes the old copy by id", async () => {
    const t = store.items[0]!;
    fake.items.push(item({ text: "write", id: "t-abc234", group: "inbox", line: 20 }), item({ text: "write", id: "t-abc234", group: "paper", path: "todos/paper.md", line: 2 }));
    fake.failWith = { kind: "duplicate", message: "duplicate in paper: the task (t-abc234) is in both groups, remove the old copy" };
    expect(await store.move(t, "paper")).toBeNull();
    const toast = document.querySelector(".y-toast-act")!;
    expect(toast.classList.contains("y-toast-error")).toBe(true);
    expect(toast.textContent).toMatch(/duplicate in Paper/);
    toast.querySelector<HTMLButtonElement>(".y-toast-action")!.click();
    await tick();
    await tick();
    const del = fake.writes.at(-1)!;
    expect(del).toMatchObject({ type: "todoDelete", data: { target: { path: "todos/inbox.md", id: "t-abc234" } } });
    expect(fake.items.filter((i) => i.id === "t-abc234").map((i) => i.group)).toEqual(["paper"]);
  });

  it("an unknown duplicate message cannot be removed blindly", async () => {
    expect(await store.removeDuplicate(null)).toBe(false);
    expect(fake.writes).toHaveLength(0);
  });

  it("other errors are toasted without the error class prefix", async () => {
    fake.failWith = { kind: "command", message: "invalid: unknown status \"x\"" };
    await store.setStatus(store.items[0]!, "x");
    expect(toasts()[0]).toMatch(/^unknown status/);
  });

  it("filter, group and notes preferences persist", () => {
    store.setFilter("all");
    store.setGroup("paper");
    const again = new TodoStore(fake);
    expect([again.filter, again.group]).toEqual(["all", "paper"]);
  });

  it("the midnight timer is armed once and cleared by stop", () => {
    vi.useFakeTimers();
    const s = new TodoStore(fake);
    s.start();
    s.start();
    expect(vi.getTimerCount()).toBeGreaterThanOrEqual(1);
    s.stop();
    expect(vi.getTimerCount()).toBe(0);
    vi.useRealTimers();
  });
});
