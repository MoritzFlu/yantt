import { open } from "@tauri-apps/plugin-dialog";
import "./styles/firstrun.css";
import { dispatch } from "./ipc";
import { appState } from "./app-state";
import { commands, runCommand } from "./registry";
import { toast } from "./shell/toast";
import { setExplorerVaultReady } from "./views/explorer";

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

export async function chooseVault(deps: VaultDeps): Promise<boolean> {
  try {
    const path = await deps.pickFolder();
    if (path === null) return false;
    const { root, created } = await deps.openVault(path);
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
    toast(`Could not open folder: ${e instanceof Error ? e.message : String(e)}`);
    return false;
  }
}

export function showWelcome(root: HTMLElement, deps: VaultDeps): () => void {
  const overlay = document.createElement("div");
  overlay.className = "y-welcome";
  const card = document.createElement("div");
  card.className = "y-welcome-card";
  const h = document.createElement("h2");
  h.textContent = "Welcome to YANTT";
  const p = document.createElement("p");
  p.textContent =
    "Pick a folder for your notes. Existing files are never changed; missing templates are added.";
  const btn = document.createElement("button");
  btn.className = "y-welcome-btn";
  btn.textContent = "Choose folder…";
  const remove = (): void => overlay.remove();
  btn.addEventListener("click", async () => {
    btn.disabled = true;
    if (await chooseVault(deps)) remove();
    else btn.disabled = false;
  });
  card.append(h, p, btn);
  overlay.append(card);
  root.append(overlay);
  return remove;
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
