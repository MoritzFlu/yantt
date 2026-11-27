import "./styles/base.css";
import "./styles/shell.css";
import { buildShell } from "./shell/layout";
import { buildActivityBar, setActiveItem } from "./shell/activitybar";
import { createDock, registerShellCommands, registerViews } from "./shell/dock";
import { refreshStatusBar, renderStatusBar } from "./shell/statusbar";
import { installKeybindings } from "./shell/keys";
import { commands, statusItems } from "./registry";
import { connectTauri } from "./bridge";
import { dispatch, onCoreEvent } from "./ipc";
import { applyTheme, prefersDark, setXtermTheme, type XtermTheme } from "./theme";
import { appState } from "./app-state";
import { registerVaultCommands, showWelcome, tauriVaultDeps } from "./firstrun";
import { setExplorerVaultReady } from "./views/explorer";
import { activeNotePath } from "./views/editor";
import { registerPasteImageCommand } from "./commands/paste-image";
import { registerMetricsCommands, reportStartupMetrics } from "./metrics";
import type { Reply, ThemePayload } from "./gen";

window.addEventListener("DOMContentLoaded", async () => {
  const root = document.getElementById("app");
  if (!root) return;
  const shell = buildShell(root);
  registerViews();
  buildActivityBar(shell.activity);
  const dock = createDock(shell.dock, (side, visible) => {
    if (side === "left") setActiveItem(shell.activity, "explorer", visible);
  });
  setActiveItem(shell.activity, "explorer", !dock.isHidden("left"));
  registerShellCommands(dock);
  statusItems.register("yantt", {
    id: "yantt",
    side: "left",
    priority: 0,
    render: (el) => {
      el.textContent = "yantt";
    },
  });
  renderStatusBar(shell.status);
  refreshStatusBar();
  for (const [slug, id, title] of [
    ["latte", "catppuccin-latte", "Catppuccin Latte"],
    ["mocha", "catppuccin-mocha", "Catppuccin Mocha"],
    ["default", "default", "Default"],
  ]) {
    commands.register(`theme.${slug}`, {
      id: `theme.${slug}`,
      title: `Theme: ${title}`,
      run: () => setTheme(id),
    });
  }
  installKeybindings();
  await startBackend();
});

function useTheme(t: ThemePayload): void {
  applyTheme(t.cssVars);
  setXtermTheme(t.xterm as unknown as XtermTheme);
}

async function setTheme(id: string): Promise<void> {
  const r: Reply = await dispatch({ type: "setTheme", data: { id } });
  if (r.type === "theme") useTheme(r.data.theme);
}

async function startBackend(): Promise<void> {
  if (!(await connectTauri())) return;
  const r = await dispatch({ type: "getStartup" });
  if (r.type !== "startup") return;
  appState.vault = r.data.vault;
  useTheme(r.data.theme);
  registerMetricsCommands();
  reportStartupMetrics();
  registerVaultCommands();
  registerPasteImageCommand(activeNotePath);
  if (typeof r.data.vault === "string") setExplorerVaultReady(true);
  else showWelcome(document.body, tauriVaultDeps);
  onCoreEvent((ev) => {
    const e = ev as { type?: string; data?: { theme?: ThemePayload } };
    if (e.type === "themeChanged" && e.data?.theme) useTheme(e.data.theme);
  });
  if (!prefersDark() && r.data.theme.id === "catppuccin-mocha") await setTheme("catppuccin-latte");
}
