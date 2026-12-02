import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebLinksAddon } from "@xterm/addon-web-links";
import "@xterm/xterm/css/xterm.css";
import type { DockviewApi } from "dockview-core";
import { onCoreEvent } from "../ipc";
import { commands, views, type View } from "../registry";
import { bottomHeight, ensurePanel, TERMINAL_HEIGHT_SHARE } from "../shell/dock";
import { getDockApi } from "../shell/api";
import { icon } from "../shell/icons";
import { toast, toastError } from "../shell/toast";
import { onXtermTheme, xtermTheme } from "../theme";
import { termBackend } from "../terminal/backend";
import { sanitisePaste } from "../terminal/sanitise";
import { terminalKeyHandler } from "../terminal/keyhandler";
import { errorText } from "../util/error";
import { showModal } from "../shell/overlay";

/** Acknowledge processed output after this many bytes, or after ACK_DELAY_MS. */
export const ACK_EVERY = 64 * 1024;
const ACK_DELAY_MS = 40;
const RESIZE_DEBOUNCE_MS = 60;
/** The exit notice waits for output still in flight (the exit event travels separately). */
const EXIT_NOTICE_DELAY_MS = 150;

const SHELLS = new Set(["sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "xonsh", "elvish", "ash"]);

/** Whether a foreground process name is an interactive shell (a login shell shows as "-bash"). */
export function isShellName(name: string): boolean {
  return SHELLS.has(name.replace(/^-/, "").split("/").pop() ?? name);
}

/** Asks before ending a terminal whose foreground process is not a shell; resolves true to close. */
export function confirmCloseRunning(process: string): Promise<boolean> {
  return new Promise((resolve) => {
    const body = document.createElement("div");
    const p = document.createElement("p");
    p.append("“", Object.assign(document.createElement("code"), { textContent: process }), "” is still running in this terminal. Closing the tab ends it.");
    body.append(p);
    showModal({
      title: "Close this terminal?",
      body,
      dismissable: true,
      actions: [
        { label: "Keep running", run: (close) => (close(), resolve(false)) },
        { label: "Close terminal", primary: true, run: (close) => (close(), resolve(true)) },
      ],
    });
  });
}

/** What other features (Send to Claude) may do with a terminal tab. */
export interface TerminalTab {
  readonly key: number;
  readonly title: string;
  /** Read-only output tab (no PTY). */
  readonly readOnly: boolean;
  /** The process has ended. */
  readonly ended: boolean;
  /** Counter value of the last focus (higher is more recent). */
  readonly lastFocus: number;
  /** Name of the foreground process, null if unknown or no PTY. */
  foreground(): Promise<string | null>;
  /** Whether the program in the terminal has enabled bracketed paste (DECSET 2004). */
  bracketedPaste(): boolean;
  /** Pastes through the core, which refuses unless the foreground process is still `claude`. */
  pasteToClaude(text: string, bracketed: boolean): Promise<void>;
  activate(): void;
}

class Tab implements TerminalTab {
  readonly key: number;
  title: string;
  readOnly: boolean;
  ended = false;
  lastFocus = 0;
  id: number | null = null;
  readonly term: Terminal;
  readonly fit = new FitAddon();
  readonly body = document.createElement("div");
  readonly button = document.createElement("button");
  private pendingAck = 0;
  private channelGen = 0;
  private ackTimer: ReturnType<typeof setTimeout> | undefined;
  private resizeTimer: ReturnType<typeof setTimeout> | undefined;
  private readonly ro: ResizeObserver | undefined;
  private lastSize = "";

  constructor(
    key: number,
    title: string,
    readOnly: boolean,
    private readonly panel: TerminalPanel,
  ) {
    this.key = key;
    this.title = title;
    this.readOnly = readOnly;
    this.body.className = "y-term";
    this.body.dataset.terminal = String(key);
    this.term = new Terminal({
      fontFamily: '"JetBrains Mono", ui-monospace, monospace',
      fontSize: 13,
      cursorBlink: !readOnly,
      scrollback: 5000,
      allowProposedApi: true,
      disableStdin: readOnly,
    });
    const t = xtermTheme();
    if (t) this.term.options.theme = { ...t };
    this.term.loadAddon(this.fit);
    this.term.loadAddon(new Unicode11Addon());
    this.term.unicode.activeVersion = "11";
    // No opener in the webview: following a link copies it.
    this.term.loadAddon(
      new WebLinksAddon((_e, uri) => {
        void navigator.clipboard?.writeText(uri).then(() => toast("Link copied"), () => undefined);
      }),
    );
    this.term.attachCustomKeyEventHandler(terminalKeyHandler(() => this.term.getSelection(), toast));
    // Pastes (Ctrl+Shift+V, middle click, context menu) never reach xterm unsanitised.
    this.body.addEventListener("paste", (ev) => this.onPaste(ev), true);
    this.term.onData((d) => this.input(d, false));
    this.term.onBinary((d) => this.input(d, true));
    this.ro = typeof ResizeObserver === "undefined" ? undefined : new ResizeObserver(() => this.scheduleFit());
  }

  private onPaste(ev: ClipboardEvent): void {
    ev.preventDefault();
    ev.stopPropagation();
    if (this.readOnly) return;
    const text = ev.clipboardData?.getData("text/plain") ?? "";
    // term.paste handles the newline convention and the bracketed-paste mode.
    if (text !== "") this.term.paste(sanitisePaste(text));
  }

  /** Attaches to the DOM (xterm needs the element in the document to measure). */
  mount(bodies: HTMLElement): void {
    bodies.append(this.body);
    this.term.open(this.body);
    this.term.textarea?.addEventListener("focus", () => (this.lastFocus = this.panel.nextFocus()));
    this.ro?.observe(this.body);
    this.fitNow();
  }

  private input(data: string, binary: boolean): void {
    if (this.id === null || this.ended || this.readOnly) return;
    void termBackend()
      .write(this.id, data, binary)
      .catch(() => undefined);
  }

  /** Sets the PTY id once known and sends the acknowledgements that waited for it. */
  attach(id: number): void {
    this.id = id;
    this.flushAck();
    this.resizeNow();
  }

  /** Output from the core. */
  output(bytes: Uint8Array): void {
    const gen = this.channelGen;
    this.term.write(bytes, () => {
      // Output of a replaced channel was forgotten by the core; do not acknowledge it.
      if (gen !== this.channelGen) return;
      this.pendingAck += bytes.length;
      if (this.pendingAck >= ACK_EVERY) this.flushAck();
      else this.ackTimer ??= setTimeout(() => this.flushAck(), ACK_DELAY_MS);
    });
  }

  private flushAck(): void {
    clearTimeout(this.ackTimer);
    this.ackTimer = undefined;
    if (this.id === null || this.pendingAck === 0) return;
    const n = this.pendingAck;
    this.pendingAck = 0;
    void termBackend()
      .ack(this.id, n)
      .catch(() => undefined);
  }

  scheduleFit(): void {
    clearTimeout(this.resizeTimer);
    this.resizeTimer = setTimeout(() => {
      this.fitNow();
      this.resizeNow();
    }, RESIZE_DEBOUNCE_MS);
  }

  fitNow(): void {
    // A hidden panel has no size; fitting then would shrink the terminal to nothing.
    if (this.body.clientWidth === 0 || this.body.clientHeight === 0) return;
    try {
      this.fit.fit();
    } catch {
      /* not measurable yet */
    }
  }

  private resizeNow(): void {
    if (this.id === null || this.ended || this.readOnly) return;
    const size = `${this.term.cols}x${this.term.rows}`;
    if (size === this.lastSize) return;
    this.lastSize = size;
    void termBackend()
      .resize(this.id, this.term.cols, this.term.rows)
      .catch(() => undefined);
  }

  setActive(on: boolean): void {
    this.body.hidden = !on;
    this.button.classList.toggle("active", on);
    this.button.setAttribute("aria-selected", String(on));
    if (on) {
      this.fitNow();
      this.resizeNow();
    }
  }

  /** One line of information from the app (not from the process), on running shells only. */
  notice(line: string): void {
    if (this.ended || this.readOnly) return;
    this.term.write(`\r\n[${line}]\r\n`);
  }

  markEnded(code: number | null): void {
    this.ended = true;
    setTimeout(() => {
      this.term.write(`\r\n[process ${code === null ? "killed" : `exited with code ${code}`}]\r\n`);
    }, EXIT_NOTICE_DELAY_MS);
    this.button.classList.add("ended");
  }

  foreground(): Promise<string | null> {
    if (this.id === null || this.ended || this.readOnly) return Promise.resolve(null);
    return termBackend()
      .foreground(this.id)
      .catch(() => null);
  }

  bracketedPaste(): boolean {
    return this.term.modes.bracketedPasteMode;
  }

  pasteToClaude(text: string, bracketed: boolean): Promise<void> {
    if (this.id === null || this.ended || this.readOnly) return Promise.reject(new Error("the terminal has ended"));
    return termBackend().paste(this.id, text, bracketed);
  }

  /** Re-attaches the terminal to a new output channel; unacknowledged output is forgotten. */
  async reattach(): Promise<void> {
    if (this.id === null || this.ended || this.readOnly) return;
    clearTimeout(this.ackTimer);
    this.ackTimer = undefined;
    this.pendingAck = 0;
    this.channelGen++;
    await termBackend().attach(this.id, (b) => this.output(b));
  }

  activate(): void {
    this.panel.activate(this);
  }

  applyTheme(t: ReturnType<typeof xtermTheme>): void {
    if (t) this.term.options.theme = { ...t };
  }

  dispose(): void {
    this.flushAck();
    clearTimeout(this.resizeTimer);
    this.ro?.disconnect();
    if (this.id !== null && !this.ended && !this.readOnly) {
      void termBackend()
        .close(this.id)
        .catch(() => undefined);
    }
    this.id = null;
    this.term.dispose();
    this.body.remove();
    this.button.remove();
  }
}

/** The terminal panel: a tab strip and one xterm per tab. */
export class TerminalPanel implements View {
  readonly id = "terminal";
  private root: HTMLElement | null = null;
  private tabsEl: HTMLElement | null = null;
  private bodiesEl: HTMLElement | null = null;
  private plus: HTMLButtonElement | null = null;
  private readonly tabs: Tab[] = [];
  private active: Tab | null = null;
  private seq = 0;
  private focusSeq = 0;
  private count = 0;
  private offTheme: (() => void) | undefined;
  private offEvents: (() => void) | undefined;

  nextFocus(): number {
    return ++this.focusSeq;
  }

  mount(el: HTMLElement): void {
    const root = document.createElement("div");
    root.className = "y-term-panel";
    this.tabsEl = document.createElement("div");
    this.tabsEl.className = "y-term-tabs";
    this.tabsEl.setAttribute("role", "tablist");
    this.plus = document.createElement("button");
    this.plus.type = "button";
    this.plus.className = "y-term-new";
    this.plus.title = "New Terminal";
    this.plus.setAttribute("aria-label", "New Terminal");
    this.plus.innerHTML = icon("plus", 14);
    this.plus.addEventListener("click", () => void this.newPty());
    this.tabsEl.append(this.plus);
    this.bodiesEl = document.createElement("div");
    this.bodiesEl.className = "y-term-bodies";
    root.append(this.tabsEl, this.bodiesEl);
    el.append(root);
    this.root = root;
    this.offTheme = onXtermTheme((t) => this.tabs.forEach((tab) => tab.applyTheme(t)));
    this.offEvents = onCoreEvent((e) => {
      if (e.type === "repoMoved") {
        for (const t of this.tabs) t.notice(`yantt: ${e.data.from} was moved to ${e.data.to}; a shell inside it still sees the old path`);
        return;
      }
      if (e.type !== "termExited") return;
      this.tabs.find((t) => t.id === e.data.id)?.markEnded(e.data.code);
    });
    current = this;
    for (const f of mountWaiters.splice(0)) f(this);
  }

  /** The tabs (PTY and output), most recently focused first. */
  list(): TerminalTab[] {
    return [...this.tabs].sort((a, b) => b.lastFocus - a.lastFocus);
  }

  private addTab(title: string, readOnly: boolean): Tab {
    if (!this.tabsEl || !this.bodiesEl || !this.plus) throw new Error("terminal panel is not mounted");
    const tab = new Tab(++this.seq, title, readOnly, this);
    tab.button.type = "button";
    tab.button.className = "y-term-tab";
    tab.button.setAttribute("role", "tab");
    const label = document.createElement("span");
    label.textContent = title;
    const close = document.createElement("span");
    close.className = "y-term-tab-close";
    close.title = "Close Terminal";
    close.innerHTML = icon("x", 12);
    close.addEventListener("click", (ev) => {
      ev.stopPropagation();
      void this.closeTab(tab);
    });
    tab.button.append(label, close);
    tab.button.addEventListener("click", () => this.activate(tab));
    this.tabsEl.insertBefore(tab.button, this.plus);
    this.tabs.push(tab);
    tab.mount(this.bodiesEl);
    this.activate(tab);
    return tab;
  }

  /** Starts a terminal: `argv` runs directly as its program, none starts the login shell. */
  async newPty(argv: string[] | null = null): Promise<TerminalTab | null> {
    const tab = this.addTab(argv ? (argv[0]?.split("/").pop() ?? "terminal") : `Terminal ${++this.count}`, false);
    try {
      // The panel may have just been shown: measure again so the PTY starts at the size it has.
      tab.fitNow();
      const id = await termBackend().open(argv, tab.term.cols, tab.term.rows, (b) => tab.output(b));
      if (!this.tabs.includes(tab)) {
        // Closed while starting.
        void termBackend()
          .close(id)
          .catch(() => undefined);
        return null;
      }
      tab.attach(id);
      tab.scheduleFit();
      tab.term.focus();
      return tab;
    } catch (e) {
      this.removeTab(tab);
      toastError(`Cannot start the terminal${argv ? ` (${argv[0]})` : ""}: ${errorText(e)}`);
      return null;
    }
  }

  /** A read-only tab with the captured output of a user command (no PTY). */
  newOutput(title: string, text: string): TerminalTab {
    const tab = this.addTab(title, true);
    tab.term.write(text.replace(/\r?\n/g, "\r\n"));
    return tab;
  }

  /** Opens a first terminal if there is none. */
  async ensureOne(): Promise<void> {
    if (this.tabs.length === 0) await this.newPty();
  }

  activate(tab: Tab | TerminalTab): void {
    const t = this.tabs.find((x) => x === tab);
    if (!t) return;
    this.active = t;
    for (const o of this.tabs) o.setActive(o === t);
    if (!t.readOnly) t.term.focus();
  }

  /** Closes a tab; asks first when its foreground process is not a shell (a running program would end). */
  async closeTab(tab: Tab, ask: (process: string) => Promise<boolean> = confirmCloseRunning): Promise<boolean> {
    if (!tab.readOnly && !tab.ended && tab.id !== null) {
      const fg = await tab.foreground();
      if (fg !== null && !isShellName(fg) && !(await ask(fg))) return false;
    }
    this.removeTab(tab);
    return true;
  }

  private removeTab(tab: Tab): void {
    const i = this.tabs.indexOf(tab);
    if (i < 0) return;
    this.tabs.splice(i, 1);
    tab.dispose();
    if (this.active === tab) {
      this.active = null;
      const next = this.tabs[Math.min(i, this.tabs.length - 1)];
      if (next) this.activate(next);
    }
  }

  dispose(): void {
    this.offTheme?.();
    this.offEvents?.();
    for (const t of [...this.tabs]) this.removeTab(t);
    this.root?.remove();
    this.root = null;
    if (current === this) current = null;
  }

  state(): unknown {
    return null;
  }
}


let current: TerminalPanel | null = null;
const mountWaiters: Array<(p: TerminalPanel) => void> = [];

/** The mounted terminal panel, if any. */
export function terminalPanel(): TerminalPanel | null {
  return current;
}

/** Shows the bottom panel with the terminal tab active; resolves once the view is mounted. */
export async function showTerminal(api: DockviewApi | undefined = getDockApi()): Promise<TerminalPanel | null> {
  if (!api) return current;
  const panel = ensurePanel(api, "terminal");
  if (!panel) return current;
  const wasHidden = !panel.group.api.isVisible;
  panel.group.api.setVisible(true);
  panel.api.setActive();
  // A terminal panel that opens small is of no use for Claude Code: give it two fifths of the window.
  if (wasHidden && api.height > 0 && panel.group.api.height < bottomHeight(api, TERMINAL_HEIGHT_SHARE) * 0.8) {
    panel.group.api.setSize({ height: bottomHeight(api, TERMINAL_HEIGHT_SHARE) });
  }
  if (current) return current;
  return new Promise((resolve) => {
    mountWaiters.push(resolve);
    setTimeout(() => resolve(current), 2000);
  });
}

/** Terminal segment of the top bar / palette: shows the panel and makes sure a terminal exists. */
export async function openTerminalPanel(api?: DockviewApi): Promise<TerminalPanel | null> {
  const p = await showTerminal(api);
  await p?.ensureOne();
  return p;
}

/** Called when the Terminal segment made the bottom group visible. */
export function terminalShown(): void {
  if (views.has("terminal")) void openTerminalPanel().catch(() => undefined);
}

/** Shows a user command's output in a read-only terminal tab. */
export async function showCommandOutput(title: string, text: string): Promise<void> {
  const p = await showTerminal();
  if (!p) {
    toast(`${title}: ${text.slice(0, 200)}`);
    return;
  }
  p.newOutput(title, text);
}

/** Registers the view and its commands (once). */
export function registerTerminalView(): void {
  if (views.has("terminal")) return;
  const factory = (): View => new TerminalPanel();
  views.register("terminal", factory);
  // Layouts saved before M5 hold the terminal panel as a "placeholder" titled Terminal.
  const placeholder = views.get("placeholder");
  if (placeholder) {
    views.unregister("placeholder");
    views.register("placeholder", (p) => ((p as { title?: string } | undefined)?.title === "Terminal" ? factory() : placeholder(p)));
  }
  commands.register("terminal.new", {
    id: "terminal.new",
    title: "Terminal: New Terminal",
    run: async () => {
      const p = await showTerminal();
      await p?.newPty();
    },
  });
  commands.register("terminal.toggle", {
    id: "terminal.toggle",
    title: "Terminal: Show Terminal",
    run: async () => void (await openTerminalPanel()),
  });
}
