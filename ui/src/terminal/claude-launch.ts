import { dispatch } from "../ipc";
import { showModal } from "../shell/overlay";

/** What the core knows about the `claude` program (`claudeInfo`). */
export interface ClaudeInfo {
  /** Absolute path of the program, null when it is not installed. */
  path: string | null;
  /** The folder it would start in. */
  folder: string;
  confirmed: boolean;
}

export interface LaunchDeps {
  info(): Promise<ClaudeInfo>;
  /** Asks the user; true to start the program. */
  ask(path: string, folder: string): Promise<boolean>;
  confirm(path: string): Promise<void>;
  notify(msg: string): void;
}

/** The confirmation dialog of the first launch of a `claude` program (D103): it names the path and the folder. */
export function askLaunch(path: string, folder: string): Promise<boolean> {
  return new Promise((resolve) => {
    const body = document.createElement("div");
    body.className = "y-claude-confirm";
    const q = document.createElement("p");
    q.append("Start ");
    const p = document.createElement("code");
    p.className = "y-claude-path";
    p.textContent = path;
    q.append(p, " in ");
    const f = document.createElement("code");
    f.className = "y-claude-folder";
    f.textContent = folder;
    q.append(f, "?");
    const why = document.createElement("p");
    why.className = "y-muted";
    why.textContent = "YANTT runs this program in a terminal tab and pastes the selection into it. It asks once per program path; a different path asks again.";
    body.append(q, why);
    showModal({
      title: "Start claude?",
      body,
      dismissable: true,
      actions: [
        { label: "Cancel", run: (close) => (close(), resolve(false)) },
        { label: "Start claude", primary: true, run: (close) => (close(), resolve(true)) },
      ],
    });
  });
}

export const defaultLaunchDeps = (notify: (m: string) => void): LaunchDeps => ({
  async info() {
    const r = await dispatch({ type: "claudeInfo" });
    if (r.type !== "claudeInfo") throw new Error("unexpected reply");
    return r.data;
  },
  ask: askLaunch,
  async confirm(path) {
    await dispatch({ type: "claudeConfirm", data: { path } });
  },
  notify,
});

/**
 * The absolute path of the `claude` program to start, after the user confirmed it (asked once per
 * resolved path); null if it is not installed or the user declined.
 */
export async function resolveClaude(deps: LaunchDeps): Promise<string | null> {
  let info: ClaudeInfo;
  try {
    info = await deps.info();
  } catch (e) {
    deps.notify(`Cannot start claude: ${e instanceof Error ? e.message : String(e)}`);
    return null;
  }
  if (!info.path) {
    deps.notify("claude was not found. Install it, or set the program path under Settings > General (Claude program).");
    return null;
  }
  if (!info.confirmed) {
    if (!(await deps.ask(info.path, info.folder))) return null;
    try {
      await deps.confirm(info.path);
    } catch (e) {
      deps.notify(`Cannot start claude: ${e instanceof Error ? e.message : String(e)}`);
      return null;
    }
  }
  return info.path;
}
