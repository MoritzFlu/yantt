import { dispatch, onCoreEvent } from "./ipc";
import { runCommand } from "./registry";
import { toast } from "./shell/toast";
import { errorText } from "./util/error";

export interface TrayDeps {
  run(id: string): Promise<void>;
  notify(message: string): void;
}

/** Runs the commands chosen in the tray menu (the core queues them; this takes and runs them in order). */
export async function runTrayCommands(deps: TrayDeps): Promise<void> {
  const r = await dispatch({ type: "takeTrayCommands" });
  if (r.type !== "trayCommands") return;
  for (const id of r.data.ids) {
    try {
      await deps.run(id);
    } catch (e) {
      // An unknown id is a typo in [[tray.items]]; say so instead of doing nothing.
      deps.notify(`Tray: cannot run "${id}": ${errorText(e)}`);
    }
  }
}

/** Takes the queued commands now (the app may have started from the tray menu) and whenever the core announces more. */
export function installTrayCommands(deps: TrayDeps = { run: runCommand, notify: toast }): () => void {
  const go = (): void => void runTrayCommands(deps).catch((e) => console.warn("tray commands failed", e));
  const off = onCoreEvent((e) => {
    if (e.type === "trayCommands") go();
  });
  go();
  return off;
}

/** Whether the close button hides the window to the tray, as the core last said. */
export interface HideOnClose {
  get(): boolean;
  dispose(): void;
}

/**
 * Follows `trayChanged` and asks `trayStatus` once at start. A `trayStatus` reply that
 * arrives after a `trayChanged` is older than it and is ignored.
 */
export function trackHideOnClose(): HideOnClose {
  let value = false;
  let changed = false;
  const off = onCoreEvent((e) => {
    if (e.type !== "trayChanged") return;
    value = e.data.hideOnClose;
    changed = true;
  });
  void dispatch({ type: "trayStatus" })
    .then((r) => {
      if (!changed && r.type === "trayStatus") value = r.data.hideOnClose;
    })
    .catch((err) => console.warn("trayStatus failed", err));
  return { get: () => value, dispose: off };
}
