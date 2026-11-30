import "../styles/quickinput.css";
import { claimQuickInput } from "../shell/quickinput";
import { toast } from "../shell/toast";
import { colourVar, groupMatches, parseQuickAdd, statusMatches, type QuickAdd } from "./model";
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

/** What a capture line means for the task store: parsed words, resolved dates, what blocks adding. */
export interface TaskPreview {
  parsed: QuickAdd;
  scheduled: string | null;
  due: string | null;
  /** Date words the core could not read (`!someday`). */
  badDates: string[];
  /** True if the line can be added as it is. */
  valid: boolean;
}

/**
 * Task side of the capture grammar (D102), shared by the quick-add box and the capture box:
 * parses a line, resolves its dates through the core, shows the result as chips and adds it.
 */
export class TaskComposer {
  constructor(
    readonly store: TodoStore,
    private readonly defaultGroup: string | null = null,
  ) {}

  parse(line: string): QuickAdd {
    return parseQuickAdd(line, this.store.groups, this.store.settings.statuses);
  }

  targetGroup(p: QuickAdd): string {
    return p.group?.id ?? this.defaultGroup ?? this.store.settings.defaultGroup;
  }

  /** Resolves the typed date words through the core (one date parser). */
  async preview(line: string): Promise<TaskPreview> {
    const parsed = this.parse(line);
    const bad: string[] = [];
    const one = async (w: string | null, mark: string): Promise<string | null> => {
      if (w === null) return null;
      try {
        const r = await this.store.dateDeps().parseDate(w);
        if (r.date) return r.date;
      } catch {
        /* treated as not a date */
      }
      bad.push(`${mark}${w}`);
      return null;
    };
    const scheduled = await one(parsed.scheduled, "!");
    const due = await one(parsed.due, "^");
    return { parsed, scheduled, due, badDates: bad, valid: bad.length === 0 && parsed.problems.length === 0 };
  }

  /** Chips that show how the line was understood; red ones are what blocks Enter. */
  chips(pv: TaskPreview): HTMLElement[] {
    const { parsed: p } = pv;
    const chips: HTMLElement[] = [chip(`@${this.targetGroup(p)}`, "y-ta-group")];
    if (p.status) chips.push(chip(`status:${p.status}`, "y-task-status", this.store.statusColour(p.status)));
    if (pv.scheduled) chips.push(chip(`scheduled ${pv.scheduled}`));
    if (pv.due) chips.push(chip(`due ${pv.due}`));
    for (const b of pv.badDates) chips.push(chip(`${b}: not a date`, "y-ta-bad"));
    for (const x of p.problems) chips.push(chip(x.message, "y-ta-bad"));
    for (const h of p.hints) chips.push(chip(h, "y-ta-hint-chip"));
    return chips;
  }

  /** The `@group` / `status:` word being typed at the end of the line and what it could complete to. */
  completions(line: string): { word: string; options: string[] } | null {
    const w = /(?:^|\s)(@|status:|#)([^\s]*)$/i.exec(line);
    if (!w) return null;
    const kind = w[1]!.toLowerCase();
    const options = kind === "@" ? groupMatches(this.store.groups, w[2]!).map((g) => g.id) : statusMatches(this.store.settings.statuses, w[2]!).map((x) => x.name);
    return { word: `${w[1]}${w[2]}`, options: options.slice(0, 6).map((o) => (kind === "@" ? `@${o}` : `status:${o}`)) };
  }

  /**
   * Adds the task. `createGroups`: unknown `@group` words are created first (the explicit
   * "create" answer, never a silent default). Resolves to the group id, or null when nothing was added.
   */
  async submit(line: string, createGroups = false): Promise<string | null> {
    let pv = await this.preview(line);
    if (!pv.parsed.text) return null;
    if (createGroups) {
      for (const pr of pv.parsed.problems.filter((x) => x.kind === "group" && x.create)) await this.store.createGroup(pr.create!);
      pv = await this.preview(line);
    }
    if (!pv.valid) return null;
    const group = this.targetGroup(pv.parsed);
    const w = await this.store.add({ text: pv.parsed.text, group, status: pv.parsed.status, scheduled: pv.scheduled, due: pv.due });
    return w ? group : null;
  }
}

function chip(text: string, cls = "", colour?: string): HTMLElement {
  const c = el("span", `y-chip y-ta-chip ${cls}`.trim(), text);
  if (colour) c.style.setProperty("--chip", colourVar(colour));
  return c;
}

/**
 * The quick-add popover: one text field in the quick-input style. `@group`, `status:x`,
 * `!date` (scheduled) and `^date` (due) words are fields (dates: today, tomorrow, mon, +3d,
 * 12-03, 2026-12-03); the rest is the text. A word that names nothing known turns red and
 * blocks Enter: fix it, or Ctrl+Enter creates the unknown group. Tab completes `@gr` /
 * `status:w`. Enter adds, Esc cancels. Returns a function that closes it.
 */
export function openQuickAdd(opts: QuickAddOptions = {}, store: TodoStore = todoStore()): () => void {
  const backdrop = el("div", "y-modal-backdrop y-qi-backdrop");
  const card = el("div", "y-qi y-ta");
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-label", "Add task");
  const input = el("input", "y-qi-input y-ta-input");
  input.type = "text";
  input.placeholder = "New task… (@group status:x !today ^fri)";
  input.spellcheck = false;
  input.autocomplete = "off";
  input.setAttribute("aria-label", "Task text");
  const preview = el("div", "y-ta-preview");
  preview.setAttribute("aria-live", "polite");
  const sugg = el("div", "y-ta-sugg y-muted");
  sugg.hidden = true;
  const hint = el("div", "y-ta-hint y-muted", "@group · status:x · !date scheduled · ^date due · Enter adds · Esc cancels");
  card.append(input, preview, sugg, hint);
  backdrop.append(card);
  const opener = document.activeElement as HTMLElement | null;

  const composer = new TaskComposer(store, opts.group ?? null);
  let closed = false;
  let seq = 0;
  let busy = false;
  const release = claimQuickInput(() => close());
  function close(restore = true): void {
    if (closed) return;
    closed = true;
    release();
    backdrop.remove();
    if (restore && opener?.isConnected && (!document.activeElement || document.activeElement === document.body)) opener.focus({ preventScroll: true });
  }

  async function update(): Promise<void> {
    const my = ++seq;
    const pv = await composer.preview(input.value);
    if (closed || my !== seq) return;
    preview.replaceChildren(...composer.chips(pv));
    preview.dataset.valid = String(pv.valid);
    const c = composer.completions(input.value);
    sugg.hidden = !c || c.options.length === 0;
    sugg.textContent = c && c.options.length ? `Tab: ${c.options.join("  ")}` : "";
  }

  async function submit(create: boolean): Promise<void> {
    if (busy) return;
    const p = composer.parse(input.value);
    if (!p.text) return;
    busy = true; // before the first await: a second Enter meanwhile adds nothing
    try {
      const pv = await composer.preview(input.value);
      const creatable = pv.badDates.length === 0 && pv.parsed.problems.length > 0 && pv.parsed.problems.every((x) => x.kind === "group" && x.create);
      if (!pv.valid && !(create && creatable)) {
        void update();
        if (creatable) toast("Unknown group: press Ctrl+Enter to create it, or fix the name");
        return;
      }
      const group = await composer.submit(input.value, create);
      if (!group) return; // the error is toasted; the text stays for another try
      toast(`Added to ${store.groupName(group)}`);
      close();
    } finally {
      busy = false;
    }
  }

  input.addEventListener("input", () => void update());
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      void submit(e.ctrlKey || e.metaKey);
    } else if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Tab" && !e.shiftKey) {
      const c = composer.completions(input.value);
      if (c && c.options.length) {
        e.preventDefault();
        input.value = `${input.value.slice(0, input.value.length - c.word.length)}${c.options[0]} `;
        void update();
      }
    }
  });
  input.addEventListener("blur", () => close(false));
  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) close();
  });
  (opts.root ?? document.body).append(backdrop);
  input.focus();
  void update();
  void store.refresh();
  return close;
}
