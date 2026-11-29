import { activeEditor, lastFocusedPath } from "../editor/controllers";
import { commands } from "../registry";
import { toast, toastError } from "../shell/toast";
import { showTerminal, terminalPanel, type TerminalTab } from "../views/terminal";

/** How long a freshly started `claude` gets to enable bracketed paste. */
export const PASTE_MODE_TIMEOUT_MS = 5000;
const POLL_MS = 50;

const PASTE_START = "\x1b[200~";
const PASTE_END = "\x1b[201~";

/**
 * Makes `text` safe to paste into a terminal: removes ESC, C0 controls except tab
 * and newline (CRLF becomes LF; a lone CR is dropped), DEL, the C1 controls
 * U+0080..U+009F and the bracketed-paste markers (`[200~`, `[201~`, with or
 * without their ESC, also when removing one assembles another). Invariant 20.
 */
export function sanitisePaste(text: string): string {
  let s = text.replace(/\r\n/g, "\n");
  // eslint-disable-next-line no-control-regex
  s = s.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, "");
  for (let prev = ""; prev !== s; ) {
    prev = s;
    s = s.replace(/\[20[01]~/g, "");
  }
  return s;
}

/** Line numbers (1-based, inclusive) of a selection; a selection that ends at a line start stops before it. */
export function lineRange(doc: { lineAt(pos: number): { number: number; from: number } }, from: number, to: number): [number, number] {
  const a = doc.lineAt(from).number;
  let b = doc.lineAt(to).number;
  if (to > from && to === doc.lineAt(to).from && b > a) b -= 1;
  return [a, b];
}

/** The text sent to Claude: an @-mention with the line range, then the selection in a code fence. */
export function buildPayload(path: string, a: number, b: number, selection: string): string {
  const runs = selection.match(/`+/g) ?? [];
  const fence = "`".repeat(Math.max(3, ...runs.map((r) => r.length + 1)));
  const body = selection.endsWith("\n") ? selection.slice(0, -1) : selection;
  return `@${path}#L${a}-${b}\n${fence}\n${body}\n${fence}\n`;
}

export interface SendHost {
  /** Terminal tabs with a PTY, most recently focused first. */
  tabs(): TerminalTab[];
  /** Starts `claude` as the program of a new terminal; null if it could not be started (already reported). */
  spawnClaude(): Promise<TerminalTab | null>;
  /** Shows the terminal tab. */
  reveal(tab: TerminalTab): void;
  notify(msg: string): void;
  sleep(ms: number): Promise<void>;
  now(): number;
}

export type SendResult = "sent" | "refused" | "timeout" | "failed";

/** Pastes sanitised `payload` into `tab`; never sends Enter. */
export function pasteInto(tab: TerminalTab, payload: string, notify: (m: string) => void): SendResult {
  const clean = sanitisePaste(payload);
  if (tab.bracketedPaste()) {
    tab.sendInput(`${PASTE_START}${clean.replace(/\n/g, "\r")}${PASTE_END}`);
    return "sent";
  }
  if (clean.includes("\n")) {
    notify("This terminal has not enabled bracketed paste, so a multi-line selection is not sent.");
    return "refused";
  }
  tab.sendInput(clean);
  return "sent";
}

async function findClaude(tabs: TerminalTab[]): Promise<TerminalTab | null> {
  for (const t of tabs) {
    if (t.readOnly || t.ended) continue;
    if ((await t.foreground()) === "claude") return t;
  }
  return null;
}

/**
 * Sends `payload` to Claude: the most recently focused terminal whose foreground
 * process is `claude`, else a new terminal running `claude` (waiting up to 5 s
 * for its paste mode). Pastes only; Enter is never sent.
 */
export async function sendToClaude(payload: string, host: SendHost): Promise<SendResult> {
  let target = await findClaude(host.tabs());
  if (!target) {
    target = await host.spawnClaude();
    if (!target) return "failed";
    const t0 = host.now();
    while (!target.bracketedPaste()) {
      if (target.ended) {
        host.notify("claude exited before it could receive the selection.");
        return "failed";
      }
      if (host.now() - t0 >= PASTE_MODE_TIMEOUT_MS) {
        host.notify("claude did not become ready within 5 s; nothing was sent.");
        return "timeout";
      }
      await host.sleep(POLL_MS);
    }
  }
  const r = pasteInto(target, payload, host.notify);
  if (r === "sent") host.reveal(target);
  return r;
}

export const panelHost: SendHost = {
  tabs: () => terminalPanel()?.list().filter((t) => !t.readOnly && !t.ended) ?? [],
  async spawnClaude() {
    const p = await showTerminal();
    return (await p?.newPty(["claude"])) ?? null;
  },
  reveal(tab) {
    void showTerminal().then(() => tab.activate());
  },
  notify: (m) => toast(m, 6000),
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  now: () => Date.now(),
};

/** Builds the payload from the active editor; null (with a toast) if there is nothing to send. */
export function editorPayload(): string | null {
  const ctl = activeEditor();
  const path = lastFocusedPath();
  if (!ctl || !path) {
    toast("Open a note and select some text first");
    return null;
  }
  const { from, to } = ctl.view.state.selection.main;
  if (from === to) {
    toast("Select some text to send to Claude");
    return null;
  }
  const doc = ctl.view.state.doc;
  const [a, b] = lineRange(doc, from, to);
  return buildPayload(path, a, b, ctl.view.state.sliceDoc(from, to));
}

export function registerClaudeCommands(host: SendHost = panelHost): void {
  if (commands.has("claude.sendSelection")) return;
  commands.register("claude.sendSelection", {
    id: "claude.sendSelection",
    title: "Claude: Send Selection",
    keybinding: "Ctrl+Alt+L",
    run: async () => {
      const payload = editorPayload();
      if (payload === null) return;
      try {
        await sendToClaude(payload, host);
      } catch (e) {
        toastError(`Send to Claude failed: ${e instanceof Error ? e.message : String(e)}`);
      }
    },
  });
}
