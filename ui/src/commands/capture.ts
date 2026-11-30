import "../styles/quickinput.css";
import "../styles/capture.css";
import { dispatch } from "../ipc";
import { commands } from "../registry";
import { claimQuickInput, openQuickInput, openTextInput } from "../shell/quickinput";
import { toast, toastError } from "../shell/toast";
import { listFacets, listNotes, type FacetList, type NoteList } from "../notes/cache";
import { openNoteAt } from "../editor/navigate";
import { errorText } from "../util/error";
import { TaskComposer } from "../todo/quickadd";
import { todoStore, type TodoStore } from "../todo/store";
import { existingFirst } from "../shell/pickers";
import { slugify } from "../util/slug";

export { slugify };

export interface CaptureArgs {
  title: string;
  type: string | null;
  topics: string[];
  body?: string | null;
}

export interface CaptureDeps {
  facets(): Promise<FacetList>;
  notes(): Promise<NoteList>;
  /** Creates the note in the inbox; resolves to its path. */
  capture(args: CaptureArgs): Promise<string>;
  /** Creates the note at `path` (which must not exist) from a template; resolves to its path. */
  create(path: string, template: string | null, title: string | null): Promise<string>;
  open(path: string): void;
  /** The task store for the Task mode (the app-wide one by default). */
  todo?: () => TodoStore;
}

/** Built-in types, offered next to the ones in use. */
export const BASE_TYPES = ["note", "meeting", "daily", "related-work"];

const MAX_SUGGESTIONS = 6;

export const defaultCaptureDeps: CaptureDeps = {
  facets: listFacets,
  notes: listNotes,
  async capture(a) {
    const r = await dispatch({ type: "capture", data: { title: a.title, type: a.type, topics: a.topics, body: a.body ?? null } });
    if (r.type !== "opened") throw new Error(`unexpected reply: ${r.type}`);
    // The core opened the new note as a document; the editor opens its own, so release this one.
    await dispatch({ type: "close", data: { id: r.data.id } }).catch(() => undefined);
    return r.data.path;
  },
  async create(path, template, title) {
    const r = await dispatch({ type: "createNote", data: { path, template, title } });
    if (r.type !== "created") throw new Error(`unexpected reply: ${r.type}`);
    return r.data.path;
  },
  open: (path) => openNoteAt(path),
};

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

const errText = errorText;

/** What the note line says: `Title #topic type:meeting` (the one capture grammar, D102). */
export interface NoteLine {
  title: string;
  topics: string[];
  type: string | null;
}

/** Splits a capture line into title, `#topic` words and a `type:x` word; a backslash keeps a word as text. */
export function parseNoteLine(line: string): NoteLine {
  const out: NoteLine = { title: "", topics: [], type: null };
  const keep: string[] = [];
  for (const w of line.split(/\s+/).filter(Boolean)) {
    const m = /^type:(.+)$/i.exec(w);
    if (w[0] === "\\" && /^[#@!^]/.test(w.slice(1))) keep.push(w.slice(1));
    else if (w[0] === "#" && /^[\p{L}]/u.test(w.slice(1))) out.topics.push(w.slice(1));
    else if (m) out.type = m[1]!;
    else keep.push(w);
  }
  out.title = keep.join(" ");
  return out;
}

/** Rows for a `#word` typed in the title: the exact topic, then topics that start with it, then "create" (explicit, last). */
export function topicChoices(word: string, known: readonly string[]): Array<{ value: string; create: boolean }> {
  const w = word.toLowerCase();
  const exact = known.filter((k) => k.toLowerCase() === w);
  const prefix = known.filter((k) => k.toLowerCase().startsWith(w) && k.toLowerCase() !== w).sort((a, b) => a.length - b.length || a.localeCompare(b));
  const rows = [...exact, ...prefix].map((value) => ({ value, create: false }));
  if (exact.length === 0 && w !== "") rows.push({ value: word, create: true });
  return rows;
}

/** The topic a `#word` of the title means: exact > prefix > the word itself (a new topic), unless the user chose "create". */
export function resolveTopic(word: string, known: readonly string[], forced: ReadonlySet<string>): string {
  if (forced.has(word.toLowerCase())) return word;
  const c = topicChoices(word, known)[0];
  return c && !c.create ? c.value : word;
}

/** The `#word` being typed at the end of the title (without the `#`), or null. */
export function titleHashWord(title: string): string | null {
  const m = /(?:^|\s)#([\p{L}][\p{L}\p{N}_-]*)$/u.exec(title);
  return m ? m[1]! : null;
}

/** A leading `[]` / `[ ]` / `- [ ]` marks the line as a task. */
const TASK_MARK = /^\s*(?:-\s*)?\[\s?\]\s*/;

export type CaptureMode = "note" | "task";

export interface CaptureOptions {
  /** Starts in this mode (default note). */
  mode?: CaptureMode;
  /** Task mode: the group a task without `@group` goes to. */
  group?: string | null;
  /** Focus the template list (New from Template). */
  template?: boolean;
}

/**
 * The capture box (D102): one box, Ctrl+Alt+N, with a Note | Task toggle. A note goes to
 * `inbox/` ("Inbox (notes)"), a task to the default group ("Unsorted"). The first line is the
 * title (task: the text); `#topic`, `type:x` (note) and `@group`, `status:x`, `!date`, `^due`
 * (task) are words of the line. Notes may have a body (Shift+Enter from the title) and a
 * template; a leading `[]` switches to Task. Returns a function that closes the box.
 */
export function openCaptureCard(deps: CaptureDeps = defaultCaptureDeps, root: HTMLElement = document.body, opts: CaptureOptions = {}): () => void {
  const backdrop = el("div", "y-modal-backdrop y-qi-backdrop");
  const card = el("div", "y-qi y-cc");
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-label", "Capture");
  const opener = document.activeElement as HTMLElement | null;

  const modeRow = el("div", "y-cc-mode");
  modeRow.setAttribute("role", "group");
  modeRow.setAttribute("aria-label", "Capture as");
  const modeBtn = (m: CaptureMode, label: string): HTMLButtonElement => {
    const b = el("button", "y-cc-modebtn", label);
    b.type = "button";
    b.dataset.mode = m;
    b.addEventListener("click", () => {
      setMode(m);
      title.focus();
    });
    return b;
  };
  const noteBtn = modeBtn("note", "Note");
  const taskBtn = modeBtn("task", "Task");
  const where = el("span", "y-cc-where y-muted");
  modeRow.append(noteBtn, taskBtn, where);

  const title = el("input", "y-qi-input y-cc-title");
  title.type = "text";
  title.spellcheck = false;
  title.autocomplete = "off";
  title.setAttribute("aria-label", "Title");
  title.setAttribute("aria-required", "true");

  const body = el("textarea", "y-cc-body");
  body.rows = 3;
  body.placeholder = "Body (optional)";
  body.setAttribute("aria-label", "Body");
  body.spellcheck = false;

  const row = el("div", "y-cc-row");
  const typeSel = el("select", "y-cc-type");
  typeSel.setAttribute("aria-label", "Type");
  const setTypes = (names: string[]): void => {
    const cur = typeSel.value || "note";
    typeSel.replaceChildren();
    for (const n of names) {
      const o = document.createElement("option");
      o.value = o.textContent = n;
      typeSel.append(o);
    }
    typeSel.value = names.includes(cur) ? cur : (names[0] ?? "");
  };
  setTypes(BASE_TYPES);

  const tplSel = el("select", "y-cc-template");
  tplSel.setAttribute("aria-label", "Template");
  const none = document.createElement("option");
  none.value = "";
  none.textContent = "No template";
  tplSel.append(none);

  const chipsBox = el("div", "y-cc-chips");
  const topicIn = el("input", "y-cc-topic");
  topicIn.type = "text";
  topicIn.placeholder = "Topics";
  topicIn.spellcheck = false;
  topicIn.autocomplete = "off";
  topicIn.setAttribute("aria-label", "Topics");
  chipsBox.append(topicIn);
  row.append(typeSel, tplSel, chipsBox);

  const sugg = el("div", "y-cc-sugg");
  sugg.hidden = true;
  sugg.setAttribute("role", "listbox");
  const taskPreview = el("div", "y-ta-preview y-cc-taskpreview");
  taskPreview.setAttribute("aria-live", "polite");
  const hint = el("div", "y-cc-hint y-muted");
  card.append(modeRow, title, body, row, sugg, taskPreview, hint);
  backdrop.append(card);

  const topics: string[] = [];
  let known: string[] = [];
  let shown: Array<{ value: string; create: boolean }> = [];
  /** Words of the title for which the user chose "create" instead of the existing topic they match. */
  const forced = new Set<string>();
  let active = 0;
  let closed = false;
  let busy = false;
  let mode: CaptureMode = "note";
  let composer: TaskComposer | null = null;
  const taskComposer = (): TaskComposer => (composer ??= new TaskComposer((deps.todo ?? todoStore)(), opts.group ?? null));
  let previewSeq = 0;

  deps
    .facets()
    .then((f) => {
      if (closed) return;
      setTypes([...BASE_TYPES, ...f.types.map((t) => t.name).filter((t) => !BASE_TYPES.includes(t))]);
      known = f.topics.map((t) => t.name);
      renderSugg();
    })
    .catch(() => undefined);
  deps
    .notes()
    .then((r) => {
      if (closed || r.indexing) return;
      for (const n of r.notes.filter((x) => x.path.startsWith("templates/"))) {
        const o = document.createElement("option");
        o.value = o.textContent = stemOf(n.path);
        tplSel.append(o);
      }
      if (opts.template && tplSel.options.length > 1) tplSel.selectedIndex = 1;
      syncTemplate();
    })
    .catch(() => undefined);

  const release = claimQuickInput(() => close());
  function close(restore = true): void {
    if (closed) return;
    closed = true;
    release();
    backdrop.remove();
    if (restore && opener?.isConnected && (!document.activeElement || document.activeElement === document.body)) opener.focus({ preventScroll: true });
  }

  function setMode(m: CaptureMode): void {
    mode = m;
    noteBtn.setAttribute("aria-pressed", String(m === "note"));
    taskBtn.setAttribute("aria-pressed", String(m === "task"));
    card.dataset.mode = m;
    for (const e of [body, row]) e.hidden = m === "task";
    taskPreview.hidden = m === "note";
    title.placeholder = m === "note" ? "Title (#topic type:x)" : "New task (@group status:x !today ^fri)";
    updateWhere();
    hint.textContent = m === "note" ? "Enter: capture to inbox · Ctrl+Enter: capture and open · Shift+Enter: add a body · Esc: cancel" : "Enter: add task · Ctrl+Enter: create an unknown @group · Tab: complete · Esc: cancel";
    if (m === "task") void updateTask();
    else sugg.hidden = true;
    if (m === "note") renderSugg();
  }

  /** Where the line goes: the inbox name, plus the `#topic` / `type:` words found in the title. */
  function updateWhere(): void {
    if (mode === "task") {
      where.textContent = "→ Unsorted tasks";
      return;
    }
    const l = parseNoteLine(title.value);
    where.textContent = ["→ Inbox (notes)", ...l.topics.map((t) => `#${resolveTopic(t, known, forced)}`), ...(l.type ? [`type:${l.type}`] : [])].join(" ");
  }

  function syncTemplate(): void {
    body.disabled = tplSel.value !== "";
    body.title = body.disabled ? "A template supplies the text" : "";
  }

  function renderChips(): void {
    for (const c of [...chipsBox.querySelectorAll(".y-cc-chip")]) c.remove();
    for (const t of topics) {
      const chip = el("span", "y-cc-chip", t);
      chip.dataset.topic = t;
      chipsBox.insertBefore(chip, topicIn);
    }
  }

  function addTopic(raw: string): void {
    const t = raw.trim().replace(/^#/, "");
    if (t && !topics.some((x) => x.toLowerCase() === t.toLowerCase())) topics.push(t);
    topicIn.value = "";
    active = 0;
    renderChips();
    renderSugg();
  }

  function renderSugg(): void {
    sugg.replaceChildren();
    if (mode !== "note") {
      sugg.hidden = true;
      return;
    }
    const q = topicIn.value.trim().replace(/^#/, "");
    const have = new Set(topics.map((t) => t.toLowerCase()));
    const word = q === "" ? titleHashWord(title.value) : null;
    if (word !== null) {
      // `#ts` in the title: exact > prefix > an explicit "create 'ts'" row (Tab or click picks the highlighted one).
      shown = topicChoices(word, known).slice(0, MAX_SUGGESTIONS);
    } else {
      // Existing topics first (prefix, then contains); creating the typed text is the last row.
      shown = existingFirst(
        known.filter((k) => !have.has(k.toLowerCase())),
        q,
        "topic",
        { create: !have.has(q.toLowerCase()) },
      )
        .filter(() => q !== "")
        .slice(0, MAX_SUGGESTIONS)
        .map((i) => ({ value: i.id, create: !!i.detail }));
    }
    if (active >= shown.length) active = Math.max(0, shown.length - 1);
    shown.forEach((sg, i) => {
      const r = el("div", "y-cc-sugg-row", sg.create ? (word !== null ? `create '${sg.value}' · new topic` : `${sg.value} · new topic`) : sg.value);
      r.setAttribute("role", "option");
      if (i === active) r.setAttribute("aria-selected", "true");
      r.addEventListener("mousedown", (e) => {
        e.preventDefault();
        if (word !== null) pickTitleTopic(sg);
        else {
          addTopic(sg.value);
          topicIn.focus();
        }
      });
      sugg.append(r);
    });
    sugg.hidden = shown.length === 0;
  }

  /** Completes the `#word` at the end of the title with the chosen row; "create" keeps the typed word and marks it as new. */
  function pickTitleTopic(sg: { value: string; create: boolean }): void {
    title.value = title.value.replace(/#[\p{L}][\p{L}\p{N}_-]*$/u, `#${sg.value} `);
    if (sg.create) forced.add(sg.value.toLowerCase());
    active = 0;
    updateWhere();
    renderSugg();
    title.focus();
  }

  async function updateTask(): Promise<void> {
    const my = ++previewSeq;
    const c = taskComposer();
    const pv = await c.preview(title.value);
    if (closed || my !== previewSeq || mode !== "task") return;
    taskPreview.replaceChildren(...c.chips(pv));
    taskPreview.dataset.valid = String(pv.valid);
    const comp = c.completions(title.value);
    sugg.hidden = !comp || comp.options.length === 0;
    sugg.replaceChildren();
    if (comp) for (const o of comp.options) sugg.append(el("div", "y-cc-sugg-row", o));
  }

  function fail(what: string, e: unknown): void {
    busy = false;
    toastError(`Could not ${what}: ${errText(e)}`, "Your text is still in the dialog; fix the cause and press Enter again.");
  }

  async function submitTask(createGroup: boolean): Promise<void> {
    const c = taskComposer();
    const pv = await c.preview(title.value);
    if (!pv.parsed.text) {
      title.classList.add("y-cc-invalid");
      title.focus();
      busy = false;
      return;
    }
    const creatable = pv.badDates.length === 0 && pv.parsed.problems.length > 0 && pv.parsed.problems.every((x) => x.kind === "group" && x.create);
    if (!pv.valid && !(createGroup && creatable)) {
      busy = false;
      void updateTask();
      if (creatable) toast("Unknown group: press Ctrl+Enter to create it, or fix the name");
      return;
    }
    const group = await c.submit(title.value, createGroup);
    busy = false;
    if (!group) return; // the error is toasted; the text stays
    toast(`Added to ${c.store.groupName(group)}`);
    close();
  }

  async function submitNote(andOpen: boolean): Promise<void> {
    const line = parseNoteLine(title.value);
    if (!line.title) {
      title.classList.add("y-cc-invalid");
      title.focus();
      busy = false;
      return;
    }
    if (topicIn.value.trim()) addTopic(topicIn.value);
    const allTopics = [...topics];
    for (const raw of line.topics) {
      const t = resolveTopic(raw, known, forced);
      if (!allTopics.some((x) => x.toLowerCase() === t.toLowerCase())) allTopics.push(t);
    }
    const type = line.type ?? (typeSel.value || null);
    try {
      let path: string;
      if (tplSel.value) path = await deps.create(`inbox/${todayLocal()}-${slugify(line.title)}.md`, tplSel.value, line.title);
      else path = await deps.capture({ title: line.title, type, topics: allTopics, body: body.value.trim() ? body.value.replace(/\s+$/, "") : null });
      toast(`Captured to ${path}`);
      if (andOpen) deps.open(path);
      close();
    } catch (e) {
      fail("capture the note", e);
    }
  }

  function submit(ctrl: boolean): void {
    if (busy) return;
    busy = true; // before the first await: a second Enter meanwhile adds nothing
    if (mode === "task") void submitTask(ctrl).catch((e) => fail("add the task", e));
    else void submitNote(ctrl);
  }

  title.addEventListener("input", () => {
    title.classList.remove("y-cc-invalid");
    const m = TASK_MARK.exec(title.value);
    if (m && mode === "note") {
      title.value = title.value.slice(m[0].length);
      setMode("task");
    }
    if (mode === "task") void updateTask();
    else {
      active = 0;
      updateWhere();
      renderSugg();
    }
  });
  title.addEventListener("keydown", (e) => {
    const word = mode === "note" && topicIn.value.trim() === "" ? titleHashWord(title.value) : null;
    if (word !== null && shown.length > 0 && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
      e.preventDefault();
      active = (active + (e.key === "ArrowDown" ? 1 : shown.length - 1)) % shown.length;
      renderSugg();
    } else if (word !== null && shown.length > 0 && e.key === "Tab" && !e.shiftKey) {
      e.preventDefault();
      pickTitleTopic(shown[active]!);
    } else if (e.key === "Enter" && e.shiftKey && mode === "note") {
      e.preventDefault();
      e.stopPropagation();
      body.focus();
    } else if (e.key === "Tab" && !e.shiftKey && mode === "task") {
      const c = taskComposer().completions(title.value);
      if (c && c.options.length) {
        e.preventDefault();
        title.value = `${title.value.slice(0, title.value.length - c.word.length)}${c.options[0]} `;
        void updateTask();
      }
    }
  });
  body.addEventListener("keydown", (e) => {
    // Enter is a newline in the body; Ctrl+Enter captures (handled by the card).
    if (e.key === "Enter" && !e.ctrlKey && !e.metaKey) e.stopPropagation();
  });
  tplSel.addEventListener("change", syncTemplate);
  topicIn.addEventListener("input", () => {
    active = 0;
    if (topicIn.value.endsWith(",")) addTopic(topicIn.value.slice(0, -1));
    else renderSugg();
  });
  topicIn.addEventListener("keydown", (e) => {
    if (e.key === "Backspace" && topicIn.value === "" && topics.length > 0) {
      e.preventDefault();
      topics.pop();
      renderChips();
      renderSugg();
    } else if (e.key === "ArrowDown" && shown.length) {
      e.preventDefault();
      active = (active + 1) % shown.length;
      renderSugg();
    } else if (e.key === "ArrowUp" && shown.length) {
      e.preventDefault();
      active = (active - 1 + shown.length) % shown.length;
      renderSugg();
    } else if (e.key === "Enter" && !e.ctrlKey && !e.metaKey && topicIn.value.trim() !== "") {
      // Enter in the topic box adds the highlighted suggestion (an existing topic before "new"), not the submit.
      e.preventDefault();
      e.stopPropagation();
      addTopic(shown[active]?.value ?? topicIn.value);
      active = 0;
    }
  });
  card.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      submit(e.ctrlKey || e.metaKey);
    }
  });
  card.addEventListener("focusout", (e) => {
    const to = (e as FocusEvent).relatedTarget as Node | null;
    if (to && !card.contains(to)) close(false);
  });
  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) close();
  });

  setMode(opts.mode ?? "note");
  root.append(backdrop);
  if (opts.template) tplSel.focus();
  else title.focus();
  return close;
}

/** Local date as YYYY-MM-DD. */
export function todayLocal(d: Date = new Date()): string {
  const p = (n: number): string => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`;
}

/**
 * Opens today's daily note `daily/YYYY-MM-DD.md`, creating it from the `daily`
 * template first if there is none.
 */
export async function newDailyNote(deps: CaptureDeps = defaultCaptureDeps, today: string = todayLocal()): Promise<void> {
  const r = await deps.notes();
  if (r.indexing) {
    toast("The index is still being built; try again in a moment");
    return;
  }
  const path = `daily/${today}.md`;
  if (!r.notes.some((n) => n.path === path)) {
    await deps.create(path, "daily", today);
    toast(`Created ${path}`);
  }
  deps.open(path);
}

const stemOf = (p: string): string => p.slice(p.lastIndexOf("/") + 1).replace(/\.md$/, "");

/** Quick-input over templates/*.md, then a title prompt; creates `inbox/<date>-<slug>.md` from the chosen template and opens it. */
export function newFromTemplate(deps: CaptureDeps = defaultCaptureDeps, today: string = todayLocal()): () => void {
  return openQuickInput({
    placeholder: "New from template",
    async items() {
      const r = await deps.notes();
      if (r.indexing) return [{ id: "", label: "indexing…", disabled: true }];
      const t = r.notes.filter((n) => n.path.startsWith("templates/")).map((n) => ({ id: stemOf(n.path), label: stemOf(n.path), detail: n.path }));
      return t.length ? t : [{ id: "", label: "No templates (add templates/<name>.md)", disabled: true }];
    },
    onPick(item) {
      openTextInput({
        placeholder: `Title of the new ${item.label} note`,
        onSubmit(title) {
          deps
            .create(`inbox/${today}-${slugify(title)}.md`, item.id, title)
            .then((path) => {
              toast(`Created ${path}`);
              deps.open(path);
            })
            .catch((e) => toastError(`Could not create the note: ${errText(e)}`));
        },
      });
    },
  });
}

export function registerCaptureCommands(deps: CaptureDeps = defaultCaptureDeps): void {
  const reg = (id: string, title: string, run: () => void | Promise<void>, keybinding?: string): void => {
    if (!commands.has(id)) commands.register(id, { id, title, run, ...(keybinding ? { keybinding } : {}) });
  };
  reg("notes.capture", "Notes: Capture…", () => void openCaptureCard(deps), "Ctrl+Alt+N");
  reg("notes.newDaily", "Notes: New Daily Note", () => newDailyNote(deps));
  reg("notes.newFromTemplate", "Notes: New from Template…", () => void openCaptureCard(deps, document.body, { template: true }));
}
