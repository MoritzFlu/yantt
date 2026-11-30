import { open } from "@tauri-apps/plugin-dialog";
import { dispatch } from "./ipc";
import { appState } from "./app-state";
import { commands, runCommand } from "./registry";
import { showModal } from "./shell/overlay";
import { toast, toastError } from "./shell/toast";
import { setExplorerVaultReady } from "./views/explorer";
import { closeAllEditors, flushAll, unsavedNotes } from "./views/editor";
import { errorText } from "./util/error";

export interface VaultDeps {
  pickFolder(): Promise<string | null>;
  openVault(path: string): Promise<{ root: string; created: string[] }>;
}

export const tauriVaultDeps: VaultDeps = {
  async pickFolder() {
    const r = await open({ directory: true, multiple: false, title: "Choose your notes folder" });
    return typeof r === "string" ? r : null;
  },
  async openVault(path) {
    const r = await dispatch({ type: "openVault", data: { path } });
    if (r.type !== "vaultOpened") throw new Error(`unexpected reply: ${r.type}`);
    return r.data;
  },
};

function confirmSwitch(paths: string[]): Promise<boolean> {
  return new Promise((resolve) => {
    const body = document.createElement("div");
    const ul = document.createElement("ul");
    for (const path of paths) {
      const li = document.createElement("li");
      li.textContent = path;
      ul.append(li);
    }
    const q = document.createElement("p");
    q.textContent =
      "These notes could not be saved (conflict or error). Switch anyway and lose these changes?";
    body.append(ul, q);
    showModal({
      title: "Unsaved changes",
      body,
      actions: [
        {
          label: "Cancel",
          run: (close) => {
            close();
            resolve(false);
          },
        },
        {
          label: "Switch anyway",
          primary: true,
          run: (close) => {
            close();
            resolve(true);
          },
        },
      ],
    });
  });
}

let picking = false;

export async function chooseVault(deps: VaultDeps): Promise<boolean> {
  // The native chooser is modal and parented to this window by the dialog plugin; a second click or key
  // while it is open must not open another one (D110).
  if (picking) return false;
  try {
    picking = true;
    let path: string | null;
    try {
      path = await deps.pickFolder();
    } finally {
      picking = false;
    }
    if (path === null) return false;
    await flushAll();
    const unsaved = unsavedNotes();
    if (unsaved.length > 0 && !(await confirmSwitch(unsaved))) return false;
    const { root, created } = await deps.openVault(path);
    // Ids are unique, so old tabs could not reach the new vault; close them only now.
    closeAllEditors();
    appState.vault = root;
    setExplorerVaultReady(true);
    try {
      await runCommand("explorer.refresh");
    } catch {
      // explorer may not be registered yet
    }
    toast(
      created.length
        ? `Notes folder ready (${created.length} default files added)`
        : "Notes folder opened",
    );
    return true;
  } catch (e) {
    toastError(`Could not open the folder: ${errorText(e)}`, "Check that it exists and is readable, then choose Open Folder again.");
    return false;
  }
}

export function showWelcome(root: HTMLElement, deps: VaultDeps): () => void {
  const p = document.createElement("p");
  p.textContent =
    "Pick a folder for your notes. Existing files are never changed; missing templates are added.";
  return showModal(
    {
      title: "Welcome to YANTT",
      body: p,
      actions: [
        {
          label: "Choose folder…",
          primary: true,
          run: async (close, button) => {
            button.disabled = true;
            if (await chooseVault(deps)) close();
            else button.disabled = false;
          },
        },
      ],
    },
    root,
  );
}

export function registerVaultCommands(deps: VaultDeps = tauriVaultDeps): void {
  commands.register("vault.open", {
    id: "vault.open",
    title: "Notes: Open Folder…",
    run: async () => {
      await chooseVault(deps);
    },
  });
}
