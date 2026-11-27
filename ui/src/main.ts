import "./styles/base.css";
import "./styles/shell.css";
import "./styles/preview.css";
import "katex/dist/katex.css";
import "./styles/math.css";
import { buildShell } from "./shell/layout";
import { buildActivityBar, setActiveItem } from "./shell/activitybar";
import { createDock, registerShellCommands, registerViews } from "./shell/dock";
import { refreshStatusBar, renderStatusBar } from "./shell/statusbar";
import { installKeybindings } from "./shell/keys";
import { registerQuickInputCommands } from "./commands/quickopen";
import { commands, statusItems } from "./registry";
import { connectTauri } from "./bridge";
import { disableInvoke, dispatch, onCoreEvent } from "./ipc";
import { applyTheme, prefersDark, setXtermTheme, toXtermTheme } from "./theme";
import { toast } from "./shell/toast";
import { appState } from "./app-state";
import { registerVaultCommands, showWelcome, tauriVaultDeps } from "./firstrun";
import { registerExplorerView, setExplorerVaultReady } from "./views/explorer";
import { activeNotePath, installCloseFlush, registerEditorView } from "./views/editor";
import { registerPasteImageCommand } from "./commands/paste-image";
import { registerFormatCommands } from "./commands/format";
import { loadConfig, applyConfig, registerPreferenceCommands } from "./config";
import { handleCommandFinished, registerCommandOutputView } from "./commands/user-commands";
import { registerMetricsCommands, reportStartupMetrics } from "./metrics";
import { registerOutlineView } from "./views/outline";
import { registerBacklinksView } from "./views/backlinks";
import { registerCaptureCommands } from "./commands/capture";
import { installContextReplies } from "./commands/context";
import { registerFocusCommands } from "./editor/focus";
import { registerReflowCommand } from "./commands/reflow";
import { installFocusCheck } from "./focus-check";
import "./devhandle";
import type { CoreEvent, Reply, ThemePayload } from "./gen";

window.addEventListener("DOMContentLoaded", async () => {
  const root = document.getElementById("app");
  if (!root) return;
  const shell = buildShell(root);
  registerViews();
  registerExplorerView();
  registerEditorView();
  registerOutlineView();
  registerBacklinksView();
  registerFocusCommands();
  registerReflowCommand();
  registerCommandOutputView();
  buildActivityBar(shell.activity);
  const dock = createDock(shell.dock, (side, visible) => {
    if (side === "left") setActiveItem(shell.activity, "explorer", visible);
  });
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
  registerQuickInputCommands();
  installKeybindings();
  // Waits for the backend (or its absence) before reading the saved layout.
  void dock.restore().catch((e) => console.warn("cannot restore layout", e));
  await startBackend();
});

function useTheme(t: ThemePayload): void {
  applyTheme(t.cssVars);
  setXtermTheme(toXtermTheme(t.xterm));
}

async function setTheme(id: string): Promise<void> {
  const r: Reply = await dispatch({ type: "setTheme", data: { id } });
  if (r.type === "theme") useTheme(r.data.theme);
}

async function startBackend(): Promise<void> {
  if (!(await connectTauri())) {
    disableInvoke();
    return;
  }
  await installCloseFlush().catch((e) => console.warn("close flush unavailable", e));
  const r = await dispatch({ type: "getStartup" });
  if (r.type !== "startup") return;
  appState.vault = r.data.vault;
  useTheme(r.data.theme);
  registerMetricsCommands();
  reportStartupMetrics();
  registerVaultCommands();
  registerPasteImageCommand(activeNotePath);
  registerCaptureCommands();
  installContextReplies();
  installFocusCheck();
  registerFormatCommands();
  registerPreferenceCommands();
  await loadConfig({ setTheme }).catch((e) => console.warn("cannot load config", e));
  if (typeof r.data.vault === "string") setExplorerVaultReady(true);
  else showWelcome(document.body, tauriVaultDeps);
  onCoreEvent((e: CoreEvent) => {
    switch (e.type) {
      case "themeChanged":
        useTheme(e.data.theme);
        break;
      case "toast":
        toast(e.data.message);
        break;
      case "configChanged":
        applyConfig(e.data.config, { setTheme });
        break;
      case "commandFinished":
        handleCommandFinished(e.data);
        break;
    }
  });
  if (!prefersDark() && r.data.theme.id === "catppuccin-mocha") await setTheme("catppuccin-latte");
}
