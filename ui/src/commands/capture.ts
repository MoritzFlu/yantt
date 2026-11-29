import "../styles/quickinput.css";
import "../styles/capture.css";
import { dispatch } from "../ipc";
import { commands } from "../registry";
import { claimQuickInput, openQuickInput, openTextInput } from "../shell/quickinput";
import { toast, toastError } from "../shell/toast";
import { listFacets, listNotes, type FacetList, type NoteList } from "../notes/cache";
import { openNoteAt } from "../editor/navigate";

export interface CaptureArgs {
  title: string;
  type: string | null;
  topics: string[];
}

export interface CaptureDeps {
  facets(): Promise<FacetList>;
  notes(): Promise<NoteList>;
  /** Creates the note in the inbox; resolves to its path. */
  capture(args: CaptureArgs): Promise<string>;
  /** Creates the note at `path` (which must not exist) from a template; resolves to its path. */
  create(path: string, template: string | null, title: string | null): Promise<string>;
  open(path: string): void;
}

/** Built-in types, offered next to the ones in use. */
export const BASE_TYPES = ["note", "meeting", "daily", "related-work"];

const MAX_SUGGESTIONS = 6;

export const defaultCaptureDeps: CaptureDeps = {
  facets: listFacets,
  notes: listNotes,
  async capture(a) {
    const r = await dispatch({ type: "capture", data: { title: a.title, type: a.type, topics: a.topics, body: null } });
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

function errText(e: unknown): string {
  return e instanceof Error ? e.message : typeof e === "object" && e && "message" in e ? String((e as { message: unknown }).message) : String(e);
}

/** Opens the capture card (title, type, topic chips); returns a function that closes it. */
export function openCaptureCard(deps: CaptureDeps = defaultCaptureDeps, root: HTMLElement = document.body): () => void {
  const backdrop = el("div", "y-modal-backdrop y-qi-backdrop");
  const card = el("div", "y-qi y-cc");
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-label", "Capture note");

  const title = el("input", "y-qi-input y-cc-title");
  title.type = "text";
  title.placeholder = "Title";
  title.spellcheck = false;
  title.autocomplete = "off";
  title.setAttribute("aria-label", "Title");
  title.setAttribute("aria-required", "true");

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

  const chipsBox = el("div", "y-cc-chips");
  const topicIn = el("input", "y-cc-topic");
  topicIn.type = "text";
  topicIn.placeholder = "Topics";
  topicIn.spellcheck = false;
  topicIn.autocomplete = "off";
  topicIn.setAttribute("aria-label", "Topics");
  chipsBox.append(topicIn);
  row.append(typeSel, chipsBox);

  const sugg = el("div", "y-cc-sugg");
  sugg.hidden = true;
  sugg.setAttribute("role", "listbox");
  const hint = el("div", "y-cc-hint y-muted", "Enter: capture to inbox · Ctrl+Enter: capture and open · Esc: cancel");
  card.append(title, row, sugg, hint);
  backdrop.append(card);

  const topics: string[] = [];
  let known: string[] = [];
  let shown: string[] = [];
  let active = -1;
  let closed = false;
  let busy = false;

  deps
    .facets()
    .then((f) => {
      if (closed) return;
      setTypes([...BASE_TYPES, ...f.types.map((t) => t.name).filter((t) => !BASE_TYPES.includes(t))]);
      known = f.topics.map((t) => t.name);
      renderSugg();
    })
    .catch(() => undefined);

  const release = claimQuickInput(() => close());
  function close(): void {
    if (closed) return;
    closed = true;
    release();
    backdrop.remove();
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
    renderChips();
    renderSugg();
  }

  function renderSugg(): void {
    const q = topicIn.value.trim().replace(/^#/, "").toLowerCase();
    const have = new Set(topics.map((t) => t.toLowerCase()));
    shown = known.filter((k) => !have.has(k.toLowerCase()) && (q === "" ? false : k.toLowerCase().includes(q))).slice(0, MAX_SUGGESTIONS);
    if (active >= shown.length) active = shown.length - 1;
    sugg.replaceChildren();
    shown.forEach((s, i) => {
      const r = el("div", "y-cc-sugg-row", s);
      r.setAttribute("role", "option");
      if (i === active) r.setAttribute("aria-selected", "true");
      r.addEventListener("mousedown", (e) => {
        e.preventDefault();
        addTopic(s);
        topicIn.focus();
      });
      sugg.append(r);
    });
    sugg.hidden = shown.length === 0;
  }

  async function submit(andOpen: boolean): Promise<void> {
    if (busy) return;
    const t = title.value.trim();
    if (!t) {
      title.classList.add("y-cc-invalid");
      title.focus();
      return;
    }
    if (topicIn.value.trim()) addTopic(topicIn.value);
    busy = true;
    try {
      const path = await deps.capture({ title: t, type: typeSel.value || null, topics: [...topics] });
      toast(`Captured to ${path}`);
      if (andOpen) deps.open(path);
      close();
    } catch (e) {
      busy = false;
      toastError(`Could not capture the note: ${errText(e)}`, "Your text is still in the dialog; fix the cause and press Enter again.");
    }
  }

  title.addEventListener("input", () => title.classList.remove("y-cc-invalid"));
  topicIn.addEventListener("input", () => {
    active = -1;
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
      // Enter in the topic box adds the chip; it does not submit the card.
      e.preventDefault();
      e.stopPropagation();
      addTopic(active >= 0 ? (shown[active] ?? topicIn.value) : topicIn.value);
      active = -1;
    }
  });
  card.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      close();
    } else if (e.key === "Enter") {
      e.preventDefault();
      void submit(e.ctrlKey || e.metaKey);
    }
  });
  card.addEventListener("focusout", (e) => {
    const to = (e as FocusEvent).relatedTarget as Node | null;
    if (to && !card.contains(to)) close();
  });
  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) close();
  });

  root.append(backdrop);
  title.focus();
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

/** File-name slug of a title (letters and digits, other runs become `-`). */
export function slugify(title: string): string {
  const s = title
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 60)
    .replace(/-+$/, "");
  return s || "untitled";
}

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
  reg("notes.newFromTemplate", "Notes: New from Template…", () => void newFromTemplate(deps));
}
