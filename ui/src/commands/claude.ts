import { activeEditor, lastFocusedPath } from "../editor/controllers";
import { commands } from "../registry";
import { sanitisePaste } from "../terminal/sanitise";
import { toast, toastError } from "../shell/toast";
import { showTerminal, terminalPanel, type TerminalTab } from "../views/terminal";
import { errorText } from "../util/error";
import { defaultLaunchDeps, resolveClaude } from "../terminal/claude-launch";

/** How long a freshly started `claude` gets to enable bracketed paste. */
export const PASTE_MODE_TIMEOUT_MS = 5000;
const POLL_MS = 50;

export { sanitisePaste };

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

/**
 * Pastes `payload` into `tab` through the core (`term_paste`), which sanitises it
 * again and writes only if the foreground process is still `claude` (invariant 21).
 * Never sends Enter. A multi-line payload is refused here unless bracketed paste is on.
 */
export async function pasteInto(tab: TerminalTab, payload: string, notify: (m: string) => void): Promise<SendResult> {
  const clean = sanitisePaste(payload);
  const bracketed = tab.bracketedPaste();
  if (!bracketed && clean.includes("\n")) {
    notify("This terminal has not enabled bracketed paste, so a multi-line selection is not sent.");
    return "refused";
  }
  try {
    await tab.pasteToClaude(clean, bracketed);
    return "sent";
  } catch (e) {
    notify(`Not sent to Claude: ${errorText(e)}`);
    return "refused";
  }
}

async function findClaude(tabs: TerminalTab[]): Promise<TerminalTab | null> {
  // Advisory only: the core re-checks under the write lock when pasting.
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
export async function sendToClaude(payload: string, host: SendHost, lines?: number): Promise<SendResult> {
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
  const r = await pasteInto(target, payload, host.notify);
  if (r === "sent") {
    host.reveal(target);
    host.notify(`Sent ${lines === undefined ? "the selection" : `${lines} line${lines === 1 ? "" : "s"}`} to claude. Press Enter in the terminal to submit.`);
  }
  return r;
}

export const panelHost: SendHost = {
  tabs: () => terminalPanel()?.list().filter((t) => !t.readOnly && !t.ended) ?? [],
  async spawnClaude() {
    // D103: the first launch of each resolved program needs the user's confirmation.
    const path = await resolveClaude(defaultLaunchDeps((m) => toast(m, 8000)));
    if (!path) return null;
    const p = await showTerminal();
    return (await p?.newPty([path])) ?? null;
  },
  reveal(tab) {
    void showTerminal().then(() => tab.activate());
  },
  notify: (m) => toast(m, 6000),
  sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
  now: () => Date.now(),
};

/** Builds the payload from the active editor; null (with a toast) if there is nothing to send. */
export function editorPayload(count?: { lines: number }): string | null {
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
  if (count) count.lines = b - a + 1;
  return buildPayload(path, a, b, ctl.view.state.sliceDoc(from, to));
}

export function registerClaudeCommands(host: SendHost = panelHost): void {
  if (commands.has("claude.sendSelection")) return;
  commands.register("claude.sendSelection", {
    id: "claude.sendSelection",
    title: "Claude: Send Selection",
    keybinding: "Ctrl+Alt+L",
    run: async () => {
      const count = { lines: 0 };
      const payload = editorPayload(count);
      if (payload === null) return;
      try {
        await sendToClaude(payload, host, count.lines);
      } catch (e) {
        toastError(`Send to Claude failed: ${errorText(e)}`);
      }
    },
  });
}
