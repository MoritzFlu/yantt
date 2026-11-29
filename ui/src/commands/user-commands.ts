import type { UserCommandInfo } from "../gen";
import { dispatch } from "../ipc";
import { activeEditor, lastFocusedPath } from "../editor/controllers";
import { commands, views, type View } from "../registry";
import { openInCenter } from "../shell/api";
import { toast, toastError } from "../shell/toast";
import { showCommandOutput } from "../views/terminal";

/** What a user command needs to know about the editor. */
export interface UserCommandHost {
  /** Vault-relative path of the active note. */
  activeFile(): string | null;
  /** Selected text of the active note, if any. */
  selection(): string | null;
}

export const editorHost: UserCommandHost = {
  activeFile: () => lastFocusedPath(),
  selection() {
    const ctl = activeEditor();
    if (!ctl) return null;
    const { from, to } = ctl.view.state.selection.main;
    return from === to ? null : ctl.view.state.sliceDoc(from, to);
  },
};

function errorText(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (e && typeof e === "object" && "message" in e) return String((e as { message: unknown }).message);
  return String(e);
}

/** Asks the core to run user command `name`; the result arrives as `commandFinished`. */
export async function runUserCommand(name: string, host: UserCommandHost = editorHost): Promise<void> {
  try {
    await dispatch({ type: "runUserCommand", data: { name, file: host.activeFile(), selection: host.selection() } });
  } catch (e) {
    toastError(`${name} could not be started: ${errorText(e)}`, "Check the command line in config.toml.");
  }
}

const registered = new Set<string>();

/** Makes the palette commands `user.<name>` match the configured user commands. */
export function syncUserCommands(infos: ReadonlyArray<UserCommandInfo>, host: UserCommandHost = editorHost): void {
  for (const id of registered) commands.unregister(id);
  registered.clear();
  for (const info of infos) {
    const id = `user.${info.name}`;
    if (commands.has(id)) continue;
    commands.register(id, {
      id,
      title: `Run: ${info.name}`,
      ...(info.key ? { keybinding: info.key } : {}),
      run: () => runUserCommand(info.name, host),
    });
    registered.add(id);
  }
}

// --- Output ---------------------------------------------------------------

/** Output at most this long goes to a toast. */
export const TOAST_MAX_CHARS = 300;
const OUTPUT_PANEL = "command-output";

export interface CommandResult {
  name: string;
  status: number | null;
  output: string;
}

function heading(r: CommandResult): string {
  if (r.status === 0) return r.name;
  if (r.status === null) return `${r.name} failed`;
  return `${r.name} failed (exit ${r.status})`;
}

/** One-line toast text: the heading and the first lines of the output. */
export function summarise(r: CommandResult): string {
  const lines = r.output
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l !== "");
  let body = lines.slice(0, 3).join(" | ");
  if (body.length > 200) body = `${body.slice(0, 200)}…`;
  else if (lines.length > 3) body += " …";
  return `${heading(r)}: ${body === "" ? (r.status === 0 ? "done" : "no output") : body}`;
}

let latest: CommandResult | null = null;
const mounted = new Set<() => void>();

function renderOutput(root: HTMLElement): void {
  root.replaceChildren();
  const head = document.createElement("div");
  head.className = "y-command-output-head";
  const pre = document.createElement("pre");
  if (latest) {
    head.textContent = heading(latest);
    pre.textContent = latest.output;
  } else {
    head.textContent = "No command has run yet.";
  }
  root.append(head, pre);
}

/** Registers the read-only "Command output" view (once). */
export function registerCommandOutputView(): void {
  if (views.has(OUTPUT_PANEL)) return;
  views.register(OUTPUT_PANEL, (): View => {
    let root: HTMLElement | null = null;
    const refresh = (): void => {
      if (root) renderOutput(root);
    };
    return {
      id: OUTPUT_PANEL,
      mount(el) {
        root = document.createElement("div");
        root.className = "y-command-output";
        el.appendChild(root);
        mounted.add(refresh);
        refresh();
      },
      dispose() {
        mounted.delete(refresh);
        root?.remove();
        root = null;
      },
      state: () => null,
    };
  });
}

/** Test hook: forgets the last output. */
export function resetCommandOutput(): void {
  latest = null;
  for (const f of [...mounted]) f();
}

/** Shows a finished command: a toast for notify mode or short output, else the output panel. */
export function handleCommandFinished(r: CommandResult & { outputMode: UserCommandInfo["output"] }): void {
  if (r.outputMode === "terminal") {
    // A read-only tab in the terminal panel; no PTY, nothing can be typed into it.
    const tail = r.status === 0 ? "" : `\n[${r.status === null ? "killed or failed" : `exit ${r.status}`}]`;
    void showCommandOutput(r.name, r.output + tail);
    return;
  }
  if (r.outputMode === "notify" || r.output.length <= TOAST_MAX_CHARS) {
    if (r.status === 0) toast(summarise(r), 6000);
    else toastError(summarise(r));
    return;
  }
  latest = { name: r.name, status: r.status, output: r.output };
  for (const f of [...mounted]) f();
  openInCenter(OUTPUT_PANEL, OUTPUT_PANEL, "Command output", {});
}
