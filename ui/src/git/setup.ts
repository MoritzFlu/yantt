import { showModal } from "../shell/overlay";
import { gitEnableBackup, gitInit, gitSetRemote } from "./actions";
import { gitStore } from "./store";

/** Asks whether to create a repository in the notes folder, with an optional remote address; null when cancelled. */
export function askInit(): Promise<{ remote: string } | null> {
  return new Promise((resolve) => {
    const body = document.createElement("div");
    body.className = "y-git-init";
    const p = document.createElement("p");
    p.textContent = "Backup needs a git repository in the notes folder. If there is none yet, one is created here (branch main). You can add a remote address now, or later in the Git view.";
    const input = document.createElement("input");
    input.type = "text";
    input.className = "y-git-remote";
    input.placeholder = "Remote address (optional), e.g. git@github.com:me/notes.git";
    input.setAttribute("aria-label", "Remote address");
    body.append(p, input);
    const close = showModal({
      title: "Set up backup with git?",
      body,
      dismissable: true,
      actions: [
        { label: "Cancel", run: (c) => (c(), resolve(null)) },
        { label: "Set up backup", primary: true, run: (c) => (c(), resolve({ remote: input.value.trim() })) },
      ],
    });
    void close;
    input.focus();
  });
}

/**
 * Enable Backup: without a repository it offers `git init` (and a remote address) first, then turns
 * the backup on. Returns an error text or null.
 */
export async function enableBackupFlow(ask: typeof askInit = askInit): Promise<string | null> {
  await gitStore().refresh();
  if (gitStore().vaultRepo() === null) {
    const a = await ask();
    if (!a) return "Cancelled.";
    const e = (await gitInit()) ?? (a.remote ? await gitSetRemote(a.remote) : null);
    if (e) return e;
  }
  return gitEnableBackup();
}
