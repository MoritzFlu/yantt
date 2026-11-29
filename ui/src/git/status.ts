import { statusItems } from "../registry";
import { refreshStatusBar } from "../shell/statusbar";
import { showGit } from "./commands";
import { gitStore } from "./store";
import { pillSummary } from "./text";

/** The git summary of the status pill ("✓", "↑2 ↓1", "⚠ conflict"); a click opens the Git view. */
export function registerGitStatusItem(): void {
  if (statusItems.has("git")) return;
  statusItems.register("git", {
    id: "git",
    side: "right",
    priority: 15,
    render(el) {
      const s = pillSummary(gitStore().repos());
      el.hidden = !s;
      el.textContent = s?.text ?? "";
      if (s) {
        el.dataset.state = s.state;
        el.title = `${s.title}\nClick to open the Git view`;
      }
    },
    onClick: () => showGit(),
  });
  gitStore().subscribe(refreshStatusBar);
}
