import { openQuickInput, openTextInput, type Item } from "../shell/quickinput";
import { toast } from "../shell/toast";
import type { TodoGroup, TodoItem } from "../gen";
import { longDate } from "./model";
import type { TodoDeps, TodoStore } from "./store";

/** Quick-input over the statuses (colour name, shortcut key and category as detail). */
export function pickStatus(store: TodoStore, current: TodoItem | null, onPick: (status: string) => void): () => void {
  return openQuickInput({
    placeholder: "Set status",
    items: () =>
      store.settings.statuses.map((s): Item => ({
        id: s.name,
        label: s.name,
        detail: [s.key ? `key ${s.key}` : "", s.category, current?.status === s.name ? "current" : ""].filter(Boolean).join(" · "),
      })),
    onPick: (item) => onPick(item.id),
  });
}

/**
 * Quick-input over the groups except `exclude`. Typing a name lists the matching groups first;
 * the last row creates a group of that name (`todos/<slug>.md`, ux3#10) and picks it.
 */
export function pickGroup(store: TodoStore, exclude: string | null, onPick: (group: string) => void): () => void {
  const groups = (): TodoGroup[] => store.groups.filter((g) => g.id !== exclude);
  const row = (g: TodoGroup): Item => ({ id: g.id, label: g.name, detail: `${g.open} open`, key: `${g.name} ${g.id}` });
  return openQuickInput({
    placeholder: "Move to group (type a new name to create one)",
    items: () => groups().map(row),
    isSearch: (q) => q.trim() !== "",
    search: (q) => {
      const t = q.trim().toLowerCase();
      const hit = (g: TodoGroup, f: (s: string) => boolean): boolean => f(g.name.toLowerCase()) || f(g.id);
      const all = store.groups;
      const starts = groups().filter((g) => hit(g, (s) => s.startsWith(t)));
      const has = groups().filter((g) => !starts.includes(g) && hit(g, (s) => s.includes(t)));
      const rows = [...starts, ...has].map(row);
      if (!all.some((g) => g.name.toLowerCase() === t || g.id === t)) rows.push({ id: "", label: `Create group "${q.trim()}"`, data: { create: q.trim() } });
      return rows;
    },
    onPick: (item) => {
      const create = (item.data as { create?: string } | undefined)?.create;
      if (create === undefined) {
        if (item.id) onPick(item.id);
        return;
      }
      void store.createGroup(create).then((id) => {
        if (id) onPick(id);
      });
    },
  });
}

/** Text prompt for a group name: `Tasks: New Group`. */
export function promptNewGroup(store: TodoStore, onDone?: (id: string) => void): () => void {
  return openTextInput({
    placeholder: "New group name",
    onSubmit: (name) =>
      void store.createGroup(name).then((id) => {
        if (id) {
          toast(`Created group ${name}`);
          onDone?.(id);
        }
      }),
  });
}

/**
 * Quick-input for a date: today, tomorrow, mon…sun, +3d, +2w, 12-03, 2026-12-03. The row shows
 * the date the core resolved the text to; Enter picks it. `onPick` gets an ISO date or `none` (clear).
 */
export function pickDate(store: TodoStore, what: "Schedule" | "Due", onPick: (date: string) => void, deps: Pick<TodoDeps, "parseDate"> = store.dateDeps()): () => void {
  const row = async (word: string, label: string): Promise<Item> => {
    const r = await deps.parseDate(word);
    return { id: r.date ?? "", label, detail: r.date ? `${longDate(r.date)}` : "", disabled: !r.date };
  };
  return openQuickInput({
    placeholder: `${what}: today, tomorrow, mon, +3d, 12-03 or 2026-12-03`,
    items: async () => [await row("today", "Today"), await row("tomorrow", "Tomorrow"), await row("mon", "Next Monday"), await row("+1w", "In a week"), { id: "none", label: "Clear", detail: "remove the date" }],
    isSearch: (q) => q.trim() !== "",
    search: async (q) => {
      const r = await deps.parseDate(q.trim());
      return r.date ? [{ id: r.date, label: r.date, detail: longDate(r.date) }] : [{ id: "", label: "Not a date", detail: "try today, tomorrow, mon, +3d, 12-03", disabled: true }];
    },
    onPick: (item) => onPick(item.id),
  });
}
