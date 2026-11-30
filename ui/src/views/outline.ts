import { EditorState, StateEffect } from "@codemirror/state";
import { EditorView, type ViewUpdate } from "@codemirror/view";
import { ensureSyntaxTree, syntaxTree } from "@codemirror/language";
import { commands, views, type View } from "../registry";
import { allControllers, setActiveController } from "../editor/controllers";
import { contextController, mountContextHeader, onContextChange, pinnedPath, type ContextHeader } from "./context-header";
import { getDockApi } from "../shell/api";

export interface Heading {
  level: number;
  text: string;
  /** Start of the heading's line. */
  from: number;
}

const TREE_BUDGET_MS = 50;
const DEBOUNCE_MS = 150;

/** The heading tree of `state` (ATX and Setext), in document order. */
export function headingsOf(state: EditorState, budgetMs: number = TREE_BUDGET_MS): Heading[] {
  const tree = ensureSyntaxTree(state, state.doc.length, budgetMs) ?? syntaxTree(state);
  const out: Heading[] = [];
  tree.iterate({
    enter(n) {
      const m = /^(ATX|Setext)Heading([1-6])$/.exec(n.name);
      if (!m) return;
      const line = state.doc.lineAt(n.from);
      let text: string;
      if (m[1] === "ATX") text = line.text.replace(/^\s*#{1,6}[ \t]*/, "").replace(/[ \t]+#+[ \t]*$/, "");
      else text = line.text;
      out.push({ level: Number(m[2]), text: text.trim(), from: line.from });
      return false;
    },
  });
  return out;
}

/** Index of the last heading that starts at or before `pos` (-1 if none). */
export function headingAt(hs: readonly Heading[], pos: number): number {
  let lo = 0;
  let hi = hs.length - 1;
  let ans = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if ((hs[mid] as Heading).from <= pos) {
      ans = mid;
      lo = mid + 1;
    } else hi = mid - 1;
  }
  return ans;
}

const instances = new Set<OutlineView>();
const attached = new WeakSet<EditorView>();
/** Outline scroll offset per editor, so switching tabs keeps the reading position. */
const scrolls = new WeakMap<EditorView, number>();

/** Appends (once per view) a listener that keeps open outlines in sync. */
function attach(view: EditorView): void {
  if (attached.has(view)) return;
  attached.add(view);
  view.dispatch({
    effects: StateEffect.appendConfig.of(
      EditorView.updateListener.of((u) => {
        for (const o of instances) o.viewUpdated(u);
      }),
    ),
  });
}

export class OutlineView implements View {
  readonly id = "outline";
  private root: HTMLElement | null = null;
  private view: EditorView | null = null;
  private headings: Heading[] = [];
  private shownKey = "";
  private current = -1;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private unsub: (() => void) | null = null;
  private header: ContextHeader | null = null;
  private ro: ResizeObserver | null = null;

  mount(el: HTMLElement): void {
    const root = document.createElement("div");
    root.className = "y-outline";
    root.setAttribute("role", "listbox");
    root.setAttribute("aria-label", "Outline");
    root.addEventListener("keydown", (e) => this.onKey(e));
    el.appendChild(root);
    this.header = mountContextHeader(el);
    this.root = root;
    instances.add(this);
    root.addEventListener("scroll", () => this.rememberScroll());
    // A hidden tab is detached and loses its scroll offset: put it back when it shows again.
    if (typeof ResizeObserver !== "undefined") {
      this.ro = new ResizeObserver(() => this.restoreScroll());
      this.ro.observe(root);
    }
    this.unsub = onContextChange(() => this.setView(contextController()?.view ?? null));
    this.setView(contextController()?.view ?? null);
  }

  private rememberScroll(): void {
    if (this.view && this.root && this.root.clientHeight > 0) scrolls.set(this.view, this.root.scrollTop);
  }

  private restoreScroll(): void {
    const root = this.root;
    if (!root || !this.view || root.clientHeight === 0) return;
    const y = scrolls.get(this.view);
    if (y !== undefined && root.scrollTop !== y) root.scrollTop = y;
  }

  dispose(): void {
    clearTimeout(this.timer);
    instances.delete(this);
    this.unsub?.();
    this.unsub = null;
    this.ro?.disconnect();
    this.header?.dispose();
    this.header?.el.remove();
    this.header = null;
    this.root?.remove();
    this.root = null;
    this.view = null;
  }

  state(): unknown {
    return null;
  }

  private setView(v: EditorView | null): void {
    clearTimeout(this.timer);
    if (v !== this.view) this.rememberScroll();
    const changed = v !== this.view;
    this.view = v;
    if (v) attach(v);
    this.refresh();
    if (changed) {
      this.restoreScroll();
      if (this.root && !scrolls.has(v as EditorView)) this.revealCurrent();
    }
  }

  /** Scrolls the outline so the current heading is visible. */
  private revealCurrent(): void {
    this.items()[this.current]?.scrollIntoView?.({ block: "nearest" });
  }

  /** Called by the listener appended to every editor view. */
  viewUpdated(u: ViewUpdate): void {
    if (u.view !== this.view) return;
    if (u.docChanged) {
      clearTimeout(this.timer);
      this.timer = setTimeout(() => this.refresh(), DEBOUNCE_MS);
    } else if (u.selectionSet) this.highlight();
  }

  /** Recomputes the headings now. */
  refresh(): void {
    clearTimeout(this.timer);
    const v = this.view;
    this.headings = v ? headingsOf(v.state) : [];
    this.render();
    this.highlight();
  }

  private render(): void {
    const root = this.root;
    if (!root) return;
    const key = this.view ? JSON.stringify(this.headings) : "";
    if (key === this.shownKey && root.childElementCount > 0) return;
    this.shownKey = key;
    root.textContent = "";
    if (this.headings.length === 0) {
      const m = document.createElement("div");
      m.className = "y-muted y-outline-empty";
      m.textContent = this.view ? "No headings" : pinnedPath() !== null ? "The pinned note is not open" : "No note open";
      root.appendChild(m);
      return;
    }
    this.headings.forEach((h, i) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "y-outline-item";
      b.setAttribute("role", "option");
      b.dataset.index = String(i);
      b.style.setProperty("--y-outline-level", String(h.level - 1));
      b.textContent = h.text === "" ? "(empty)" : h.text;
      b.tabIndex = -1;
      b.addEventListener("click", () => this.jump(i));
      root.appendChild(b);
    });
  }

  private items(): HTMLElement[] {
    return this.root ? [...this.root.querySelectorAll<HTMLElement>(".y-outline-item")] : [];
  }

  private highlight(): void {
    const v = this.view;
    this.current = v ? headingAt(this.headings, v.state.selection.main.head) : -1;
    const items = this.items();
    items.forEach((b, i) => {
      const on = i === this.current;
      b.classList.toggle("y-current", on);
      if (on) b.setAttribute("aria-current", "true");
      else b.removeAttribute("aria-current");
      b.setAttribute("aria-selected", String(on));
      // Roving tabindex: the current heading (or the first) is the tab stop.
      b.tabIndex = i === Math.max(this.current, 0) ? 0 : -1;
    });
  }

  /** Moves the cursor to heading `i`, centres it and focuses the editor. */
  jump(i: number): void {
    const v = this.view;
    const h = this.headings[i];
    if (!v || !h) return;
    // The owning tab may be hidden (stale outline, other group): show it before moving the cursor.
    const owner = allControllers().find((c) => c.view === v);
    if (owner) {
      getDockApi()?.getPanel(owner.panelId)?.api.setActive();
      setActiveController(owner);
    }
    v.dispatch({ selection: { anchor: h.from }, effects: EditorView.scrollIntoView(h.from, { y: "center" }), userEvent: "select" });
    v.focus();
  }

  private onKey(e: KeyboardEvent): void {
    const items = this.items();
    if (items.length === 0) return;
    const at = items.findIndex((b) => b === document.activeElement || b.contains(e.target as Node));
    let to = -1;
    switch (e.key) {
      case "ArrowDown":
        to = Math.min(items.length - 1, at + 1);
        break;
      case "ArrowUp":
        to = Math.max(0, at < 0 ? 0 : at - 1);
        break;
      case "Home":
        to = 0;
        break;
      case "End":
        to = items.length - 1;
        break;
      case "Enter":
      case " ":
        if (at >= 0) this.jump(at);
        e.preventDefault();
        return;
      case "Escape":
        this.view?.focus();
        e.preventDefault();
        return;
      default:
        return;
    }
    e.preventDefault();
    items[to]?.focus();
  }

  /** Focuses the current heading (or the first). */
  focus(): void {
    const items = this.items();
    items[Math.max(this.current, 0)]?.focus();
  }

  /** Test/diagnostic access. */
  get currentIndex(): number {
    return this.current;
  }
}

let lastOutline: OutlineView | null = null;

export function registerOutlineView(): void {
  if (!views.has("outline")) {
    views.register("outline", () => {
      const o = new OutlineView();
      lastOutline = o;
      return o;
    });
  }
  if (!commands.has("view.outline")) {
    commands.register("view.outline", {
      id: "view.outline",
      title: "View: Show Outline",
      run: () => showOutline(),
    });
  }
}

/** Shows the Context bar with the outline and focuses its list. */
export function showOutline(): void {
  const api = getDockApi();
  if (!api) return;
  let panel = api.getPanel("context");
  if (!panel) {
    panel = api.addPanel({ id: "context", component: "outline", title: "Outline", initialWidth: 300, position: { direction: "right" } });
  } else if (panel.api.component !== "outline") {
    // The context group holds another view: add the outline as a second tab.
    panel = api.getPanel("outline") ?? api.addPanel({ id: "outline", component: "outline", title: "Outline", position: { referencePanel: "context", direction: "within" } });
  }
  panel.group.api.setVisible(true);
  panel.api.setActive();
  lastOutline?.refresh();
  lastOutline?.focus();
}
