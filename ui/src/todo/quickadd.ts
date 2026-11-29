import "../styles/quickinput.css";
import { claimQuickInput } from "../shell/quickinput";
import { toast } from "../shell/toast";
import { colourVar, parseQuickAdd, type QuickAdd } from "./model";
import { todoStore, type TodoStore } from "./store";

export interface QuickAddOptions {
  /** Group a task without `@group` goes to (default: the vault's default group). */
  group?: string | null;
  root?: HTMLElement;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

/**
 * The quick-add popover: one text field in the quick-input style. `@group`, `#status`,
 * `!date` (scheduled) and `^date` (due) words are fields (dates: today, tomorrow, mon, +3d,
 * 12-03, 2026-12-03); the rest is the text; plain text goes to the inbox. A line of chips
 * shows how the text was understood, with resolved dates. Enter adds, Esc cancels.
 * Returns a function that closes it.
 */
export function openQuickAdd(opts: QuickAddOptions = {}, store: TodoStore = todoStore()): () => void {
  const backdrop = el("div", "y-modal-backdrop y-qi-backdrop");
  const card = el("div", "y-qi y-ta");
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-label", "Add task");
  const input = el("input", "y-qi-input y-ta-input");
  input.type = "text";
  input.placeholder = "New task… (@group #status !today ^fri)";
  input.spellcheck = false;
  input.autocomplete = "off";
  input.setAttribute("aria-label", "Task text");
  const preview = el("div", "y-ta-preview");
  preview.setAttribute("aria-live", "polite");
  const hint = el("div", "y-ta-hint y-muted", "@group · #status · !date scheduled · ^date due · Enter adds · Esc cancels");
  card.append(input, preview, hint);
  backdrop.append(card);

  let closed = false;
  let seq = 0;
  let busy = false;
  const release = claimQuickInput(() => close());
  function close(): void {
    if (closed) return;
    closed = true;
    release();
    backdrop.remove();
  }

  const targetGroup = (p: QuickAdd): string => p.group?.id ?? opts.group ?? store.settings.defaultGroup;

  /** Resolves the typed date words through the core (one date parser). */
  async function resolve(p: QuickAdd): Promise<{ scheduled: string | null; due: string | null; bad: string[] }> {
    const bad: string[] = [];
    const one = async (w: string | null, mark: string): Promise<string | null> => {
      if (w === null) return null;
      try {
        const r = await store.dateDeps().parseDate(w);
        if (r.date) return r.date;
      } catch {
        /* treated as not a date */
      }
      bad.push(`${mark}${w}`);
      return null;
    };
    const scheduled = await one(p.scheduled, "!");
    const due = await one(p.due, "^");
    return { scheduled, due, bad };
  }

  function chip(text: string, cls = "", colour?: string): HTMLElement {
    const c = el("span", `y-chip y-ta-chip ${cls}`.trim(), text);
    if (colour) c.style.setProperty("--chip", colourVar(colour));
    return c;
  }

  async function update(): Promise<void> {
    const my = ++seq;
    const p = parseQuickAdd(input.value, store.groups, store.settings.statuses);
    const r = await resolve(p);
    if (closed || my !== seq) return;
    const chips: HTMLElement[] = [chip(`@${targetGroup(p)}`, "y-ta-group")];
    if (p.status) chips.push(chip(`#${p.status}`, "y-task-status", store.statusColour(p.status)));
    if (r.scheduled) chips.push(chip(`scheduled ${r.scheduled}`));
    if (r.due) chips.push(chip(`due ${r.due}`));
    for (const b of r.bad) chips.push(chip(`${b}: not a date`, "y-ta-bad"));
    preview.replaceChildren(...chips);
    preview.dataset.valid = String(r.bad.length === 0);
  }

  async function submit(): Promise<void> {
    if (busy) return;
    const p = parseQuickAdd(input.value, store.groups, store.settings.statuses);
    if (!p.text) return;
    busy = true; // before the first await: a second Enter meanwhile adds nothing
    try {
      const r = await resolve(p);
      if (r.bad.length) {
        void update();
        return;
      }
      const group = targetGroup(p);
      const w = await store.add({ text: p.text, group, status: p.status, scheduled: r.scheduled, due: r.due });
      if (!w) return; // the error is toasted; the text stays for another try
      toast(`Added to ${group}`);
      close();
    } finally {
      busy = false;
    }
  }

  input.addEventListener("input", () => void update());
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      void submit();
    } else if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  });
  input.addEventListener("blur", close);
  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) close();
  });
  (opts.root ?? document.body).append(backdrop);
  input.focus();
  void update();
  void store.refresh();
  return close;
}
