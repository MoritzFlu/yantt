import "./styles/fonts.css";
import "./styles/base.css";
import "./styles/shell.css";
import "./styles/preview.css";
import "katex/dist/katex.css";
import "./styles/math.css";
import "./styles/terminal.css";
import { buildShell } from "./shell/layout";
import { buildTopbar, type Topbar } from "./shell/topbar";
import { createDock, registerShellCommands, registerViews } from "./shell/dock";
import { mountStatusPill } from "./shell/statusbar";
import { installKeybindings } from "./shell/keys";
import { registerQuickInputCommands } from "./commands/quickopen";
import { commands } from "./registry";
import { connectTauri } from "./bridge";
import { disableInvoke, dispatch, onCoreEvent } from "./ipc";
import { applyTheme, defaultThemeId, isThemePicked, markThemePicked, pairedThemeId, prefersDark, setXtermTheme, toXtermTheme } from "./theme";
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
import { registerChangesView } from "./views/changes";
import { registerTasksView } from "./views/tasks";
import { registerTodoCommands } from "./commands/todo";
import { registerRunnerCommands } from "./commands/runner";
import { todoStore } from "./todo/store";
import { registerGitView } from "./views/git";
import { registerGitCommands } from "./git/commands";
import { registerTerminalView } from "./views/terminal";
import { registerClaudeCommands } from "./commands/claude";
import { registerCiteCommands } from "./commands/cite";
import { registerGitStatusItem } from "./git/status";
import { gitStore } from "./git/store";
import { changesStore } from "./notes/changes";
import { registerCaptureCommands } from "./commands/capture";
import { installContextReplies } from "./commands/context";
import { registerFocusCommands } from "./editor/focus";
import { registerReflowCommand } from "./commands/reflow";
import { registerLintCommands } from "./commands/lint";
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
  registerChangesView();
  registerTasksView();
  registerTodoCommands();
  registerRunnerCommands();
  registerGitView();
  registerGitCommands();
  registerGitStatusItem();
  registerFocusCommands();
  registerReflowCommand();
  registerLintCommands();
  registerCommandOutputView();
  registerTerminalView();
  registerClaudeCommands();
  registerCiteCommands();
  let bar: Topbar | undefined;
  const dock = createDock(shell.dock, () => bar?.refresh());
  registerShellCommands(dock);
  bar = buildTopbar(shell.topbar, dock);
  topbar = bar;
  mountStatusPill(dock.api);
  commands.register("theme.toggle", {
    id: "theme.toggle",
    title: "Theme: Toggle Light/Dark",
    run: () => setTheme(pairedThemeId(currentTheme.id, currentTheme.appearance)),
  });
  registerQuickInputCommands();
  installKeybindings();
  // Waits for the backend (or its absence) before reading the saved layout.
  void dock.restore().catch((e) => console.warn("cannot restore layout", e));
  await startBackend();
});

let topbar: Topbar | undefined;
let currentTheme = { id: "", appearance: "dark" as "light" | "dark" };

function useTheme(t: ThemePayload): void {
  applyTheme(t.cssVars);
  setXtermTheme(toXtermTheme(t.xterm));
  currentTheme = { id: t.id, appearance: t.appearance === "light" ? "light" : "dark" };
  topbar?.setAppearance(currentTheme.appearance);
}

async function applyThemeId(id: string): Promise<void> {
  const r: Reply = await dispatch({ type: "setTheme", data: { id } });
  if (r.type === "theme") useTheme(r.data.theme);
}

/** The user picked a theme: it sticks and no longer follows the system appearance. */
async function setTheme(id: string): Promise<void> {
  markThemePicked();
  await applyThemeId(id);
}

/** Until a theme is picked the default pair follows prefers-color-scheme. */
async function followSystemTheme(): Promise<void> {
  if (isThemePicked()) return;
  const id = defaultThemeId();
  if (id !== currentTheme.id) await applyThemeId(id);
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
  changesStore();
  todoStore().start();
  gitStore();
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
  await followSystemTheme().catch((e) => console.warn("cannot apply default theme", e));
  window.matchMedia?.("(prefers-color-scheme: dark)").addEventListener?.("change", () => void followSystemTheme());
}
