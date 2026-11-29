import { openQuickInput, type Item } from "../shell/quickinput";
import type { TodoItem } from "../gen";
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

/** Quick-input over the groups except `exclude`. */
export function pickGroup(store: TodoStore, exclude: string | null, onPick: (group: string) => void): () => void {
  return openQuickInput({
    placeholder: "Move to group",
    items: () => {
      const gs = store.groups.filter((g) => g.id !== exclude);
      return gs.length ? gs.map((g): Item => ({ id: g.id, label: g.name, detail: `${g.open} open` })) : [{ id: "", label: "No other group (create one with yantt todo group add)", disabled: true }];
    },
    onPick: (item) => onPick(item.id),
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
