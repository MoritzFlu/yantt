import "../styles/quickinput.css";
import { rank, type Ranked } from "./fuzzy";

export interface Item {
  id: string;
  label: string;
  detail?: string;
  /** Text matched by the fuzzy filter instead of `label` (the label is shown first, so highlights stay valid). */
  key?: string;
  /** Not pickable (a status row such as "indexing…"). */
  disabled?: boolean;
  /** Payload for the mode's `onPick`. */
  data?: unknown;
  /** Section header shown above the first row of a run of rows with this group (empty query only). */
  group?: string;
  /** Key binding shown right-aligned in a `<kbd>`. */
  shortcut?: string;
  /** Tooltip of the row (the command id). */
  hint?: string;
}

export interface QuickInputMode {
  placeholder: string;
  items: () => Promise<Item[]> | Item[];
  onPick: (item: Item, query: string) => void;
  /** The part of the input the fuzzy filter uses (default: all of it). */
  matchQuery?: (query: string) => string;
  /** True if `query` is answered by `search` (shown as returned) instead of the fuzzy filter. */
  isSearch?: (query: string) => boolean;
  search?: (query: string) => Promise<Item[]> | Item[];
  /** Most rows shown for a query (default 50); `Infinity` shows every match. */
  limit?: number;
  /** Drops fuzzy matches that read as noise (applied to the ranked rows). */
  accept?: (r: Ranked<Item>) => boolean;
  /** More rows for the query, shown below the fuzzy rows once they arrive (e.g. full-text hits). */
  append?: (query: string, shown: readonly Item[]) => Promise<Item[]> | Item[];
  /** Text of the row shown when a non-empty query matches nothing (say what to try). */
  empty?: (query: string) => string;
}

export interface QuickInputOptions extends QuickInputMode {
  /** First typed character -> alternative mode (e.g. ">" for commands). The prefix stays in the input. */
  prefixModes?: Record<string, QuickInputMode>;
  /** Leading text for the input, e.g. ">". */
  initial?: string;
}

const MAX_VISIBLE = 12;

/** After a box closes by Enter or Esc, focus goes back to where it was (ux3#5); a click elsewhere keeps its own focus. */
function restoreFocus(el: HTMLElement | null): void {
  if (!el || !el.isConnected) return;
  const a = document.activeElement;
  if (a && a !== document.body && !(a as HTMLElement).closest?.(".y-qi-backdrop")) return;
  el.focus({ preventScroll: true });
}
let closeCurrent: (() => void) | null = null;

/** Makes `close` the current overlay (closing any open quick-input box); returns a release function. */
export function claimQuickInput(close: () => void): () => void {
  closeCurrent?.();
  closeCurrent = close;
  return () => {
    if (closeCurrent === close) closeCurrent = null;
  };
}

/** Opens the quick-input box (replacing any open one); returns a function that closes it. */
export function openQuickInput(opts: QuickInputOptions, root: HTMLElement = document.body): () => void {
  closeCurrent?.();
  const opener = document.activeElement as HTMLElement | null;
  const backdrop = document.createElement("div");
  backdrop.className = "y-modal-backdrop y-qi-backdrop";
  const box = document.createElement("div");
  box.className = "y-qi";
  const input = document.createElement("input");
  input.className = "y-qi-input";
  input.type = "text";
  input.spellcheck = false;
  input.autocomplete = "off";
  input.setAttribute("role", "combobox");
  input.setAttribute("aria-expanded", "true");
  input.setAttribute("aria-autocomplete", "list");
  const listId = `y-qi-list-${Math.random().toString(36).slice(2, 8)}`;
  input.setAttribute("aria-controls", listId);
  const list = document.createElement("div");
  list.className = "y-qi-list";
  list.id = listId;
  list.setAttribute("role", "listbox");
  box.append(input, list);
  backdrop.append(box);

  let mode: QuickInputMode = opts;
  let items: Item[] = [];
  let shown: Ranked<Item>[] = [];
  let active = 0;
  let closed = false;
  let loadSeq = 0;
  let searchSeq = 0;
  let appendSeq = 0;
  /** Items or search results are on their way; Enter pressed meanwhile waits for them. */
  let loading = false;
  let searchPending = false;
  let enterPending = false;
  /** Picks the first row once nothing is pending any more, if Enter was pressed meanwhile. */
  const settle = (): void => {
    if (!enterPending || loading || searchPending || closed) return;
    enterPending = false;
    pick(0);
  };

  const close = (restore = true): void => {
    if (closed) return;
    closed = true;
    if (closeCurrent === close) closeCurrent = null;
    backdrop.remove();
    if (restore) restoreFocus(opener);
  };
  closeCurrent = close;

  const query = (): string => (mode === opts ? input.value : input.value.slice(1));

  function setActive(i: number): void {
    active = i;
    const rows = list.querySelectorAll<HTMLElement>(".y-qi-row");
    for (let k = 0; k < rows.length; k++) {
      const r = rows[k] as HTMLElement;
      if (k === i) r.setAttribute("aria-selected", "true");
      else r.removeAttribute("aria-selected");
    }
    const r = rows[i] as HTMLElement | undefined;
    if (r) {
      input.setAttribute("aria-activedescendant", r.id);
      r.scrollIntoView?.({ block: "nearest" });
    } else input.removeAttribute("aria-activedescendant");
  }

  function highlight(el: HTMLElement, text: string, matches: number[]): void {
    const set = new Set(matches);
    let buf = "";
    let inMark = false;
    const flush = (): void => {
      if (!buf) return;
      if (inMark) {
        const m = document.createElement("mark");
        m.className = "y-qi-match";
        m.textContent = buf;
        el.append(m);
      } else el.append(document.createTextNode(buf));
      buf = "";
    };
    for (let i = 0; i < text.length; i++) {
      const hit = set.has(i);
      if (hit !== inMark) {
        flush();
        inMark = hit;
      }
      buf += text[i];
    }
    flush();
  }

  function render(): void {
    const q = query();
    const searching = !!mode.search && !!mode.isSearch?.(q);
    if (searching) {
      appendSeq++;
      const seq = ++searchSeq;
      const m = mode;
      searchPending = true;
      void Promise.resolve()
        .then(() => m.search!(q))
        .catch((): Item[] => [])
        .then((res) => {
          if (closed || seq !== searchSeq || m !== mode) return;
          searchPending = false;
          if (res.length === 0 && showEmpty(m, q)) {
            enterPending = false;
            return;
          }
          show(res.map((item) => ({ item, score: 0, matches: [] })));
          settle();
        });
      return;
    }
    searchSeq++;
    searchPending = false;
    const mq = mode.matchQuery ? mode.matchQuery(q) : q;
    let base = rank(mq, items, (t) => t.key ?? t.label, mode.limit ?? 50);
    if (mode.accept) base = base.filter(mode.accept);
    show(base, mq === "");
    const seq = ++appendSeq;
    if (!mode.append) {
      if (base.length === 0) showEmpty(mode, q);
      return;
    }
    const m = mode;
    void Promise.resolve()
      .then(() => m.append!(q, base.map((r) => r.item)))
      .catch((): Item[] => [])
      .then((extra) => {
        if (closed || seq !== appendSeq || m !== mode) return;
        if (extra.length === 0) {
          if (base.length === 0) showEmpty(m, q);
          return;
        }
        const keep = active;
        show([...base, ...extra.map((item) => ({ item, score: 0, matches: [] as number[] }))], mq === "");
        if (keep > 0 && keep < shown.length) setActive(keep);
      });
  }

  /** Shows the "No matches — try …" row of `m` for a non-empty query; false if the mode has none. */
  function showEmpty(m: QuickInputMode, q: string): boolean {
    if (!m.empty || q.trim() === "") return false;
    show([{ item: { id: "", label: m.empty(q), disabled: true }, score: 0, matches: [] }]);
    return true;
  }

  function show(rows: Ranked<Item>[], headers = false): void {
    shown = rows;
    list.replaceChildren();
    let group: string | undefined;
    shown.forEach((r, i) => {
      if (headers && r.item.group !== undefined && r.item.group !== group) {
        group = r.item.group;
        const h = document.createElement("div");
        h.className = "y-qi-group";
        h.setAttribute("role", "presentation");
        h.textContent = group;
        list.append(h);
      }
      const row = document.createElement("div");
      row.className = r.item.disabled ? "y-qi-row y-qi-disabled" : "y-qi-row";
      row.id = `${listId}-${i}`;
      row.setAttribute("role", "option");
      if (r.item.hint) row.title = r.item.hint;
      const label = document.createElement("span");
      label.className = "y-qi-label";
      highlight(label, r.item.label, r.matches);
      row.append(label);
      if (r.item.detail) {
        const d = document.createElement("span");
        d.className = "y-qi-detail";
        d.textContent = r.item.detail;
        row.append(d);
      }
      if (r.item.shortcut) {
        const k = document.createElement("kbd");
        k.className = "y-qi-key";
        k.textContent = r.item.shortcut;
        row.append(k);
      }
      row.addEventListener("mouseenter", () => setActive(i));
      row.addEventListener("click", () => pick(i));
      list.append(row);
    });
    list.hidden = shown.length === 0;
    setActive(0);
  }

  function pick(i: number): void {
    const r = shown[i];
    if (!r || r.item.disabled) return;
    const m = mode;
    const q = query();
    close();
    m.onPick(r.item, q);
  }

  async function load(): Promise<void> {
    const seq = ++loadSeq;
    loading = true;
    input.placeholder = mode.placeholder;
    let got: Item[];
    try {
      got = await mode.items();
    } catch {
      got = [];
    }
    if (closed || seq !== loadSeq) return;
    loading = false;
    items = got;
    render();
    settle();
  }

  function modeFor(value: string): QuickInputMode {
    const p = value[0];
    return (p !== undefined && opts.prefixModes?.[p]) || opts;
  }

  input.addEventListener("input", () => {
    enterPending = false;
    const next = modeFor(input.value);
    if (next !== mode) {
      mode = next;
      items = [];
      void load();
    } else render();
  });
  input.addEventListener("keydown", (e) => {
    const n = shown.length;
    switch (e.key) {
      case "ArrowDown":
        e.preventDefault();
        if (n) setActive((active + 1) % n);
        break;
      case "ArrowUp":
        e.preventDefault();
        if (n) setActive((active - 1 + n) % n);
        break;
      case "Enter":
        e.preventDefault();
        if (loading || searchPending) enterPending = true;
        else pick(active);
        break;
      case "Escape":
        e.preventDefault();
        close();
        break;
    }
  });
  input.addEventListener("blur", () => close(false));
  list.addEventListener("mousedown", (e) => e.preventDefault()); // keep focus in the input
  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) close();
  });

  root.append(backdrop);
  input.value = opts.initial ?? "";
  mode = modeFor(input.value);
  input.focus();
  void load();
  return close;
}

export interface TextInputOptions {
  placeholder: string;
  /** Text the box starts with (selected, so typing replaces it). */
  initial?: string;
  onSubmit: (text: string) => void;
}

/** Opens the box as a free-text prompt (replacing any open one); Enter submits the trimmed, non-empty text. */
export function openTextInput(opts: TextInputOptions, root: HTMLElement = document.body): () => void {
  closeCurrent?.();
  const opener = document.activeElement as HTMLElement | null;
  const backdrop = document.createElement("div");
  backdrop.className = "y-modal-backdrop y-qi-backdrop";
  const box = document.createElement("div");
  box.className = "y-qi";
  const input = document.createElement("input");
  input.className = "y-qi-input";
  input.type = "text";
  input.spellcheck = false;
  input.autocomplete = "off";
  input.placeholder = opts.placeholder;
  input.value = opts.initial ?? "";
  box.append(input);
  backdrop.append(box);
  let closed = false;
  const close = (restore = true): void => {
    if (closed) return;
    closed = true;
    if (closeCurrent === close) closeCurrent = null;
    backdrop.remove();
    if (restore) restoreFocus(opener);
  };
  closeCurrent = close;
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      const text = input.value.trim();
      if (!text) return;
      close();
      opts.onSubmit(text);
    } else if (e.key === "Escape") {
      e.preventDefault();
      close();
    }
  });
  input.addEventListener("blur", () => close(false));
  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) close();
  });
  root.append(backdrop);
  input.focus();
  if (opts.initial) input.select();
  return close;
}
