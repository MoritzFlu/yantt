import "./styles/base.css";
import "./styles/shell.css";
import { buildShell } from "./shell/layout";
import { buildActivityBar, setActiveItem } from "./shell/activitybar";
import { createDock, registerShellCommands, registerViews } from "./shell/dock";
import { refreshStatusBar, renderStatusBar } from "./shell/statusbar";
import { installKeybindings } from "./shell/keys";
import { statusItems } from "./registry";

window.addEventListener("DOMContentLoaded", () => {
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
  installKeybindings();
});
