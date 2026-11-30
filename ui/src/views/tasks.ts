import "../styles/tasks.css";
import { commands, views, type View } from "../registry";
import { openNoteAt } from "../editor/navigate";
import { getDockApi } from "../shell/api";
import { ensurePanel } from "../shell/dock";
import { anchorOf, isMenuKey, openContextMenu, type MenuItem } from "../shell/contextmenu";
import { toast } from "../shell/toast";
import type { TodoItem, TodoWrite } from "../gen";
import { FILTERS, buildSections, colourVar, dateLabel, filterItems, isDefaultStatus, itemKey, parseQuickAdd, type Filter, type QuickAdd, type Section } from "../todo/model";
import { pickDate, pickGroup, promptNewGroup } from "../todo/prompts";
import { openTextInput } from "../shell/quickinput";
import { defaultCaptureDeps, openCaptureCard } from "../commands/capture";
import { todoStore, type TodoStore } from "../todo/store";

export interface TasksDeps {
  store(): TodoStore;
  open(path: string, at: { line: number }): void;
  add(group: string | null): void;
}

const defaultDeps: TasksDeps = {
  store: todoStore,
  open: (p, at) => openNoteAt(p, at),
  add: (group) => void openCaptureCard(defaultCaptureDeps, document.body, { mode: "task", group }),
};

const FILTER_LABEL: Record<Filter, string> = { today: "Today", open: "Open", all: "All" };

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/**
 * The Tasks tab of the Context bar: tasks grouped by group (or by note for the read-only
 * "from notes" tasks), filter Today | Open | All, keyboard-first (see the key table in
 * docs/design/ui.md). The store does the writes; this view only shows its state.
 */
export class TasksView implements View {
  readonly id = "tasks";
  private root: HTMLElement | null = null;
  private list: HTMLElement | null = null;
  private head: HTMLElement | null = null;
  private store: TodoStore | null = null;
  private off: (() => void) | null = null;
  private sel: string | null = null;
  private lastIndex = 0;
  /** The selected task left the view (done, moved, scheduled away): nothing is selected until a navigation key (D101). */
  private moved = false;
  private seenView = "";
  private editing = false;
  private stale = false;
  /** Tasks whose sub-tasks are shown (by key). */
  private readonly expanded = new Set<string>();

  constructor(private readonly deps: TasksDeps = defaultDeps) {}

  mount(el0: HTMLElement): void {
    const root = el("div", "y-tasks");
    root.dataset.view = "tasks";
    this.head = el("div", "y-tasks-head");
    this.list = el("div", "y-tasks-list");
    this.list.tabIndex = 0;
    this.list.setAttribute("role", "listbox");
    this.list.setAttribute("aria-label", "Tasks");
    root.append(this.head, this.list, el("div", "y-tasks-keys y-muted", "Space done · S status · D schedule · M move · E edit · N new · Del delete"));
    el0.appendChild(root);
    this.root = root;
    this.list.addEventListener("keydown", (e) => this.onKey(e));
    this.list.addEventListener("contextmenu", (e) => {
      const row = (e.target as HTMLElement).closest<HTMLElement>(".y-task-row");
      const item = row ? this.store?.find(row.dataset.key ?? "") : undefined;
      if (!item) return;
      e.preventDefault();
      this.sel = itemKey(item);
      this.render();
      this.menu(item, { x: e.clientX, y: e.clientY });
    });
    const store = this.deps.store();
    this.store = store;
    this.off = store.subscribe(() => this.render());
    this.render();
    void store.refresh();
  }

  dispose(): void {
    this.off?.();
    this.off = null;
    this.root?.remove();
    this.root = null;
  }

  state(): unknown {
    return null;
  }

  // ------------------------------------------------------------ rendering

  private sections(): Section[] {
    const s = this.store!;
    return buildSections(s.items, s.groups, s.settings, s.filter, s.group);
  }

  private flat(): TodoItem[] {
    return this.sections().flatMap((x) => x.items);
  }

  private selected(): TodoItem | undefined {
    return this.sel ? this.flat().find((i) => itemKey(i) === this.sel) : undefined;
  }

  private render(): void {
    const { root, list, store } = this;
    if (!root || !list || !store) return;
    if (this.editing) {
      this.stale = true;
      return;
    }
    const hadFocus = root.contains(document.activeElement);
    this.renderHead();
    const sections = this.sections();
    const flat = sections.flatMap((s) => s.items);
    const view = `${store.filter}|${store.group ?? ""}|${store.showNotes}`;
    if (view !== this.seenView) {
      // Another filter or group: a fresh list, start at its first task.
      this.seenView = view;
      this.moved = false;
      this.sel = null;
    }
    if (!flat.some((i) => itemKey(i) === this.sel)) {
      if (this.sel !== null) {
        // The row left the view. Keep nothing selected (D101): the next editing key must not act
        // on whichever task slid into its place; a navigation key picks that neighbour.
        this.moved = true;
        this.sel = null;
      } else if (!this.moved) this.sel = flat.length ? itemKey(flat[0]!) : null;
    } else this.moved = false;
    if (this.sel !== null) this.lastIndex = Math.max(0, flat.findIndex((i) => itemKey(i) === this.sel));
    else this.lastIndex = Math.min(this.lastIndex, Math.max(0, flat.length - 1));
    this.head?.classList.toggle("y-tasks-moved", this.moved);
    if (flat.length === 0) {
      list.replaceChildren(this.empty());
      list.removeAttribute("aria-activedescendant");
      return;
    }
    const note = this.moved ? el("div", "y-tasks-movednote y-muted", "That task left this list. Press ↓ or ↑ to select the next one.") : null;
    if (note) note.setAttribute("role", "status");
    list.replaceChildren(...(note ? [note] : []), ...sections.map((s) => this.section(s)));
    const row = this.rowEl(this.sel);
    if (row) {
      list.setAttribute("aria-activedescendant", row.id);
      if (hadFocus) list.focus({ preventScroll: true });
      const lr = list.getBoundingClientRect();
      const rr = row.getBoundingClientRect();
      if (rr.top < lr.top) list.scrollTop -= lr.top - rr.top;
      else if (rr.bottom > lr.bottom) list.scrollTop += rr.bottom - lr.bottom;
    }
  }

  private renderHead(): void {
    const { head, store } = this;
    if (!head || !store) return;
    const seg = el("div", "y-tasks-seg");
    seg.setAttribute("role", "group");
    seg.setAttribute("aria-label", "Filter");
    for (const f of FILTERS) {
      const b = el("button", "y-tasks-segbtn", FILTER_LABEL[f]);
      b.type = "button";
      b.dataset.filter = f;
      b.setAttribute("aria-pressed", String(store.filter === f));
      b.title = `Show ${FILTER_LABEL[f].toLowerCase()} tasks (key ${FILTERS.indexOf(f) + 1})`;
      b.addEventListener("click", () => store.setFilter(f));
      seg.append(b);
    }
    const cur = store.group ? store.groups.find((g) => g.id === store.group) : undefined;
    const sel = el("button", "y-tasks-btn y-tasks-group", `${cur ? cur.name : "All groups"} ▾`);
    sel.type = "button";
    sel.setAttribute("aria-haspopup", "menu");
    sel.setAttribute("aria-label", `Group: ${cur ? cur.name : "all groups"}`);
    sel.title = "Show one group or all";
    sel.addEventListener("click", () => {
      const items: MenuItem[] = [{ id: "", label: "All groups", run: () => store.setGroup(null) }, ...store.groups.map((g) => ({ id: g.id, label: g.open ? `${g.name} (${g.open})` : g.name, run: () => store.setGroup(g.id) }))];
      items.push({ id: "new-group", label: "New group…", separatorBefore: true, run: () => promptNewGroup(store, (id) => store.setGroup(id)) });
      if (cur) {
        items.push({ id: "rename-group", label: `Rename "${cur.name}"…`, run: () => this.renameGroup(cur.id, cur.name) });
        items.push({ id: "delete-group", label: `Delete "${cur.name}"`, disabled: cur.open + cur.done > 0 || cur.id === store.settings.defaultGroup, run: () => void store.deleteGroup(cur.id) });
      }
      openContextMenu(items, anchorOf(sel), { returnFocus: sel, label: "Group" });
    });
    const notes = el("button", "y-tasks-btn y-tasks-notes", "Notes");
    notes.type = "button";
    notes.setAttribute("aria-pressed", String(store.showNotes));
    notes.title = "Show the tasks of ordinary notes too (read-only)";
    notes.addEventListener("click", () => store.setShowNotes(!store.showNotes));
    const add = el("button", "y-tasks-btn y-tasks-add", "+");
    add.type = "button";
    add.title = "Add a task (Ctrl+Alt+K)";
    add.setAttribute("aria-label", "Add task");
    add.addEventListener("click", () => this.deps.add(this.currentGroup()));
    head.replaceChildren(seg, sel, notes, add);
  }

  private renameGroup(id: string, name: string): void {
    openTextInput({ placeholder: `Rename group "${name}" to`, initial: name, onSubmit: (n) => void this.store?.renameGroup(id, n) });
  }

  private empty(): HTMLElement {
    const store = this.store!;
    const box = el("div", "y-tasks-empty y-muted");
    const p = el("div", "y-tasks-empty-text");
    const btns: HTMLElement[] = [];
    const button = (label: string, run: () => void): void => {
      const b = el("button", "y-tasks-btn", label);
      b.type = "button";
      b.addEventListener("click", run);
      btns.push(b);
    };
    const anyOpen = filterItems(store.items, "open").length > 0;
    if (store.indexing && !store.loaded) p.textContent = "indexing…";
    else if (store.group) p.textContent = `No tasks in ${store.groupName(store.group)}. Press N to add one.`;
    else if (store.items.length === 0) {
      p.textContent = "No tasks yet. Ctrl+Alt+K adds a task from anywhere; plain text goes to Unsorted, @group status:x !today set fields.";
      button("Add your first task", () => this.deps.add(null));
    } else if (store.filter === "today") {
      p.textContent = "Nothing scheduled for today. Select a task and press D to schedule it.";
      if (anyOpen) button("Show open", () => store.setFilter("open"));
    } else {
      p.textContent = "Inbox zero. Ctrl+Alt+K adds a task from anywhere.";
      button("Add a task", () => this.deps.add(null));
    }
    box.append(p, ...btns);
    return box;
  }

  private section(s: Section): HTMLElement {
    const box = el("div", "y-task-sec");
    box.setAttribute("role", "group");
    box.setAttribute("aria-label", s.title);
    const head = el("div", "y-task-sechead");
    if (s.group?.color) {
      const dot = el("span", "y-task-dot");
      dot.style.setProperty("--chip", colourVar(s.group.color));
      head.append(dot);
    }
    if (s.note) {
      const link = el("button", "y-task-notelink", s.title);
      link.type = "button";
      link.title = `Open ${s.items[0]!.path}`;
      link.addEventListener("click", () => this.deps.open(s.items[0]!.path, { line: 1 }));
      head.append(link);
    } else head.append(el("span", "y-task-secname", s.title));
    head.append(el("span", "y-task-seccount y-muted", String(s.items.filter((i) => i.category !== "done").length)));
    box.append(head, ...s.items.flatMap((i, n) => [this.row(i, `${s.id}-${n}`), ...this.subList(i)]));
    return box;
  }

  /** The sub-tasks of an expanded task, one line each (read-only; edit them in the file). */
  private subList(i: TodoItem): HTMLElement[] {
    if (!this.expanded.has(itemKey(i)) || !i.subtaskItems) return [];
    const ul = el("div", "y-task-subs");
    for (const [done, text] of i.subtaskItems) {
      const li = el("div", `y-task-subitem${done ? " y-task-isdone" : ""}`, `${done ? "☑" : "☐"} ${text}`);
      li.title = text;
      ul.append(li);
    }
    return [ul];
  }

  private setExpanded(i: TodoItem, on: boolean): void {
    if (!i.subtaskItems) return;
    if (on) this.expanded.add(itemKey(i));
    else this.expanded.delete(itemKey(i));
    this.render();
  }

  private rowEl(key: string | null): HTMLElement | null {
    if (!key || !this.list) return null;
    return [...this.list.querySelectorAll<HTMLElement>(".y-task-row")].find((r) => r.dataset.key === key) ?? null;
  }

  private row(i: TodoItem, id: string): HTMLElement {
    const store = this.store!;
    const key = itemKey(i);
    const done = i.category === "done";
    const row = el("div", "y-task-row");
    row.id = `y-task-${id.replace(/[^\w-]/g, "_")}`;
    row.setAttribute("role", "option");
    row.dataset.key = key;
    row.dataset.path = i.path;
    row.dataset.line = String(i.line);
    row.dataset.status = i.status;
    if (done) row.classList.add("y-task-isdone");
    row.setAttribute("aria-selected", String(key === this.sel));
    if (key === this.sel) row.classList.add("y-task-selected");
    const box = el("input", "y-task-check");
    box.type = "checkbox";
    box.checked = done;
    box.tabIndex = -1;
    box.disabled = i.noteTask;
    box.setAttribute("aria-label", done ? "Done" : "Not done");
    box.addEventListener("click", (e) => {
      e.stopPropagation();
      this.sel = key;
      void this.after(store.toggleDone(i));
    });
    const text = el("span", "y-task-text", i.text);
    text.title = i.text;
    row.append(box, text);
    if (i.subtasks) {
      const open = this.expanded.has(key);
      const sub = el("button", "y-task-sub y-muted", `${open ? "▾" : "▸"} ${i.subtasks[0]}/${i.subtasks[1]}`);
      sub.type = "button";
      sub.tabIndex = -1;
      sub.title = `${i.subtasks[0]} of ${i.subtasks[1]} sub-tasks done (click or → ← to show or hide)`;
      sub.setAttribute("aria-expanded", String(open));
      sub.addEventListener("click", (e) => {
        e.stopPropagation();
        this.sel = key;
        this.setExpanded(i, !open);
      });
      row.append(sub);
    }
    if (!i.noteTask && !isDefaultStatus(store.settings, i)) {
      const chip = el("button", "y-chip y-task-status", i.status);
      chip.type = "button";
      chip.style.setProperty("--chip", colourVar(store.statusColour(i.status)));
      chip.title = `Status: ${i.status} (click or S to change)`;
      chip.setAttribute("aria-label", `Status ${i.status}`);
      chip.tabIndex = -1;
      chip.addEventListener("click", (e) => {
        e.stopPropagation();
        this.sel = key;
        this.render();
        this.status(i);
      });
      row.append(chip);
    }
    const today = store.today;
    const badge = (kind: "scheduled" | "due", date: string): void => {
      const late = !done && date < today;
      const b = el("span", `y-task-badge y-task-${kind}${late ? " y-overdue" : ""}`, `${kind === "due" ? "due " : ""}${dateLabel(date, today)}`);
      b.title = `${kind === "due" ? "Due" : "Scheduled"} ${date}${late ? " (overdue)" : ""}`;
      b.setAttribute("aria-label", b.title);
      row.append(b);
    };
    if (i.scheduled) badge("scheduled", i.scheduled);
    if (i.due) badge("due", i.due);
    if (i.noteTask) {
      const src = el("button", "y-task-src y-muted", `L${i.line}`);
      src.type = "button";
      src.tabIndex = -1;
      src.title = `Open ${i.path} at line ${i.line}`;
      src.addEventListener("click", (e) => {
        e.stopPropagation();
        this.deps.open(i.path, { line: i.line });
      });
      row.append(src);
    }
    row.addEventListener("click", () => {
      this.sel = key;
      this.moved = false;
      this.render();
      this.list?.focus();
    });
    row.addEventListener("dblclick", () => this.deps.open(i.path, { line: i.line }));
    return row;
  }

  // ------------------------------------------------------------ actions

  /** The group a new task goes to: the selected task's, else the group filter, else the default. */
  private currentGroup(): string | null {
    const i = this.selected();
    if (i && !i.noteTask) return i.group;
    return this.store?.group ?? null;
  }

  private async after(p: Promise<TodoWrite | null>): Promise<void> {
    const w = await p;
    if (w && this.store) {
      this.sel = this.store.keyAfter(w);
      this.render();
    }
  }

  private readOnly(i: TodoItem): boolean {
    if (!i.noteTask) return false;
    toast("Tasks from notes are read-only here. Enter opens the note.");
    return true;
  }

  private status(i: TodoItem): void {
    if (this.readOnly(i)) return;
    // A menu under the task, not a box in the middle of the window; the key labels pick (ux3#21).
    const store = this.store!;
    const row = this.rowEl(itemKey(i));
    const items: MenuItem[] = store.settings.statuses.map((s) => ({
      id: s.name,
      label: s.name,
      ...(s.key ? { accel: s.key } : {}),
      current: s.name === i.status,
      run: () => void this.after(store.setStatus(i, s.name)),
    }));
    openContextMenu(items, row ? anchorOf(row) : { x: 0, y: 0 }, { returnFocus: this.list, label: "Set status" });
  }

  private schedule(i: TodoItem, what: "Schedule" | "Due"): void {
    if (this.readOnly(i)) return;
    pickDate(this.store!, what, (d) => void this.after(this.store!.schedule(i, what === "Due" ? { due: d } : { scheduled: d })));
  }

  private move(i: TodoItem): void {
    if (this.readOnly(i)) return;
    pickGroup(this.store!, i.group, (g) => void this.after(this.store!.move(i, g)));
  }

  private startEdit(i: TodoItem): void {
    if (this.readOnly(i)) return;
    const row = this.rowEl(itemKey(i));
    const span = row?.querySelector<HTMLElement>(".y-task-text");
    if (!row || !span) return;
    const input = el("input", "y-task-edit");
    input.type = "text";
    input.value = i.text;
    input.spellcheck = false;
    input.setAttribute("aria-label", "Task text");
    this.editing = true;
    let done = false;
    const finish = (commit: boolean): void => {
      if (done) return;
      done = true;
      this.editing = false;
      const text = input.value.trim();
      this.stale = false;
      const q = commit && text ? parseQuickAdd(text, this.store!.groups, this.store!.settings.statuses) : null;
      if (q && q.problems.length > 0) {
        // A word that names nothing known: say so and keep the text, nothing is written.
        done = false;
        this.editing = true;
        toast(q.problems[0]!.message);
        input.focus();
        return;
      }
      if (q && (q.text !== i.text || q.group || q.status || q.scheduled || q.due)) void this.applyEdit(i, q);
      else this.render();
      this.list?.focus();
    };
    input.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Enter") {
        e.preventDefault();
        finish(true);
      } else if (e.key === "Escape") {
        e.preventDefault();
        finish(false);
      }
    });
    input.addEventListener("blur", () => finish(false));
    span.replaceWith(input);
    input.focus();
    input.select();
  }

  /** E accepts the capture grammar (`@group status:x !date ^date`): the text, then each field the line names. */
  private async applyEdit(i: TodoItem, q: QuickAdd): Promise<void> {
    const store = this.store!;
    let cur = i;
    let last: TodoWrite | null = null;
    const step = async (p: Promise<TodoWrite | null>): Promise<boolean> => {
      const w = await p;
      if (!w) return false;
      last = w;
      cur = store.find(store.keyAfter(w)) ?? cur;
      return true;
    };
    // Tokens only (no words left): keep the old text. The first failed write stops the rest.
    const dates = { ...(q.scheduled !== null ? { scheduled: q.scheduled } : {}), ...(q.due !== null ? { due: q.due } : {}) };
    if (q.text !== "" && q.text !== i.text && !(await step(store.edit(cur, q.text)))) return this.render();
    if (q.status !== null && q.status !== cur.status && !(await step(store.setStatus(cur, q.status)))) return this.render();
    if ((q.scheduled !== null || q.due !== null) && !(await step(store.schedule(cur, dates)))) return this.render();
    if (q.group !== null && q.group.id !== cur.group) await step(store.move(cur, q.group.id));
    if (last) this.sel = store.keyAfter(last);
    this.render();
  }

  private remove(i: TodoItem): void {
    if (this.readOnly(i)) return;
    void this.store!.remove(i);
  }

  private menu(i: TodoItem, at: { x: number; y: number }): void {
    const open: MenuItem = { id: "open", label: "Open in editor", run: () => this.deps.open(i.path, { line: i.line }) };
    const items: MenuItem[] = i.noteTask
      ? [open]
      : [
          { id: "done", label: i.category === "done" ? "Reopen" : "Mark done", run: () => void this.after(this.store!.toggleDone(i)) },
          { id: "status", label: "Status…", run: () => this.status(i) },
          { id: "schedule", label: "Schedule…", run: () => this.schedule(i, "Schedule") },
          { id: "due", label: "Due date…", run: () => this.schedule(i, "Due") },
          { id: "move", label: "Move to group…", run: () => this.move(i) },
          { id: "edit", label: "Edit text", run: () => this.startEdit(i) },
          { ...open, separatorBefore: true },
          { id: "delete", label: "Delete", run: () => this.remove(i) },
        ];
    openContextMenu(items, at, { returnFocus: this.list, label: "Task actions" });
  }

  private onKey(e: KeyboardEvent): void {
    const t = e.target as HTMLElement;
    if (t.tagName === "INPUT" || t.tagName === "SELECT") return;
    const store = this.store!;
    if (e.ctrlKey || e.metaKey) return;
    const flat = this.flat();
    const i = this.selected();
    const move = (to: number): void => {
      const n = flat[Math.max(0, Math.min(flat.length - 1, to))];
      if (!n) return;
      this.sel = itemKey(n);
      this.moved = false;
      this.render();
    };
    const at = i ? flat.indexOf(i) : -1;
    const stop = (): void => {
      e.preventDefault();
      e.stopPropagation();
    };
    if (isMenuKey(e)) {
      if (!i) return;
      stop();
      const r = this.rowEl(itemKey(i));
      this.menu(i, r ? anchorOf(r) : { x: 0, y: 0 });
      return;
    }
    if (e.altKey) return;
    const k = e.shiftKey && e.key.length === 1 ? e.key.toLowerCase() : e.key;
    switch (k) {
      case "ArrowDown":
      case "j":
        stop();
        // With nothing selected (the task left the list) the neighbour that slid up is next.
        move(i ? at + 1 : this.moved ? this.lastIndex : 0);
        return;
      case "ArrowUp":
      case "k":
        stop();
        move(i ? at - 1 : this.moved ? this.lastIndex - 1 : 0);
        return;
      case "Home":
        stop();
        move(0);
        return;
      case "End":
        stop();
        move(flat.length - 1);
        return;
      case "1":
      case "2":
      case "3":
        stop();
        store.setFilter(FILTERS[Number(k) - 1]!);
        return;
      case "n":
      case "+":
        stop();
        this.deps.add(this.currentGroup());
        return;
    }
    if (!i) return;
    switch (e.key === " " ? " " : k) {
      case " ":
        stop();
        if (!this.readOnly(i)) void this.after(store.toggleDone(i));
        break;
      case "Enter":
        stop();
        this.deps.open(i.path, { line: i.line });
        break;
      case "s":
        stop();
        this.status(i);
        break;
      case "[":
      case "]":
        stop();
        if (!this.readOnly(i)) void this.after(store.cycleStatus(i, e.key === "]" ? 1 : -1));
        break;
      case "d":
        stop();
        if (e.shiftKey) this.schedule(i, "Due");
        else this.schedule(i, "Schedule");
        break;
      case "m":
        stop();
        this.move(i);
        break;
      case "e":
      case "F2":
        stop();
        this.startEdit(i);
        break;
      case "ArrowRight":
        if (i.subtaskItems) {
          stop();
          this.setExpanded(i, true);
        }
        break;
      case "ArrowLeft":
        if (i.subtaskItems) {
          stop();
          this.setExpanded(i, false);
        }
        break;
      case "Delete":
        stop();
        this.remove(i);
        break;
    }
  }

  /** Test and command hook: select the row of `key`. */
  select(key: string): void {
    this.sel = key;
    this.render();
  }
}

/** Shows the Context bar with the Tasks tab; `filter` switches the filter first. */
export function showTasks(filter?: Filter): void {
  if (filter) todoStore().setFilter(filter);
  const api = getDockApi();
  if (!api) return;
  const panel = ensurePanel(api, "tasks");
  if (!panel) return;
  panel.group.api.setVisible(true);
  panel.api.setActive();
}

export function registerTasksView(deps: TasksDeps = defaultDeps): void {
  if (!views.has("tasks")) views.register("tasks", () => new TasksView(deps));
  if (!commands.has("view.tasks"))
    commands.register("view.tasks", { id: "view.tasks", title: "View: Show Tasks", run: () => showTasks() });
}
