import "./styles/fonts.css";
import "./styles/base.css";
import "./styles/shell.css";
import "./styles/preview.css";
import "katex/dist/katex.css";
import "./styles/math.css";
import "./styles/terminal.css";
import "./styles/settings.css";
import { buildShell } from "./shell/layout";
import { buildTopbar, type Topbar } from "./shell/topbar";
import { createDock, registerShellCommands, registerViews } from "./shell/dock";
import { mountStatusPill } from "./shell/statusbar";
import { installKeybindings } from "./shell/keys";
import { registerQuickInputCommands } from "./commands/quickopen";
import { commands } from "./registry";
import { connectTauri } from "./bridge";
import { disableInvoke, dispatch, onCoreEvent } from "./ipc";
import { installTrayCommands } from "./tray";
import { applyTheme, defaultThemeId, isThemePinned, onThemeUnpinned, setThemeChoice, pairedThemeId, prefersDark, setXtermTheme, toXtermTheme } from "./theme";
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
import { registerSettingsView } from "./views/settings/view";
import { setConfigTheme } from "./views/settings/store";
import { registerTextFileView } from "./views/textfile";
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
import { registerTrashCommands } from "./commands/trash";
import { registerCaptureCommands } from "./commands/capture";
import { installContextReplies } from "./commands/context";
import { registerFocusCommands } from "./editor/focus";
import { registerReflowCommand } from "./commands/reflow";
import { registerFindCommands } from "./commands/find";
import { registerLintCommands } from "./commands/lint";
import { installFocusCheck } from "./focus-check";
import "./devhandle";
import type { CoreEvent, Reply, ThemePayload } from "./gen";

window.addEventListener("DOMContentLoaded", async () => {
  const root = document.getElementById("app");
  if (!root) return;
  const shell = buildShell(root);
  registerViews();
  registerSettingsView();
  registerTextFileView();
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
  registerFindCommands();
  registerLintCommands();
  registerCommandOutputView();
  registerTerminalView();
  registerClaudeCommands();
  registerCiteCommands();
  registerTrashCommands();
  let bar: Topbar | undefined;
  const dock = createDock(shell.dock, () => bar?.refresh());
  registerShellCommands(dock);
  bar = buildTopbar(shell.topbar, dock);
  topbar = bar;
  mountStatusPill(dock.api);
  commands.register("theme.toggle", {
    id: "theme.toggle",
    title: "Theme: Toggle Light/Dark",
    run: () => toggleTheme(),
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

async function applyThemeId(id: string, remember = true): Promise<void> {
  const r: Reply = await dispatch({ type: remember ? "setTheme" : "previewTheme", data: { id } });
  if (r.type === "theme") useTheme(r.data.theme);
}

/** The quick toggle: a session override within the pair, kept in the state file (shown in Settings). */
async function toggleTheme(): Promise<void> {
  setThemeChoice({ overridden: true });
  await applyThemeId(pairedThemeId(currentTheme.id, currentTheme.appearance));
}

/** The theme picked from the palette or Settings: stored in config.toml only; the core pushes it back. */
async function setTheme(id: string): Promise<void> {
  const r = await setConfigTheme(id);
  if (!r.ok) toast(`Theme not saved: ${r.errors[0]?.message ?? "unknown error"}`);
  else setThemeChoice({ overridden: false });
}

/** Until a theme is chosen the default pair follows prefers-color-scheme. */
async function followSystemTheme(): Promise<void> {
  if (isThemePinned()) return;
  const id = defaultThemeId();
  if (id !== currentTheme.id) await applyThemeId(id, false);
}

/** Called by `loadConfig`/`configChanged`: config.toml's theme, and the unpinned case. */
function configTheme(theme: string | null): void {
  setThemeChoice(theme !== null ? { config: theme, overridden: false } : { config: null });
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
  setThemeChoice({ overridden: r.data.pinned });
  onThemeUnpinned(() => void followSystemTheme().catch((e) => console.warn("cannot apply default theme", e)));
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
  await loadConfig({ setTheme, configTheme }).catch((e) => console.warn("cannot load config", e));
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
        applyConfig(e.data.config, { setTheme, configTheme });
        break;
      case "commandFinished":
        handleCommandFinished(e.data);
        break;
    }
  });
  installTrayCommands();
  await followSystemTheme().catch((e) => console.warn("cannot apply default theme", e));
  window.matchMedia?.("(prefers-color-scheme: dark)").addEventListener?.("change", () => void followSystemTheme());
}
