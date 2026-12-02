import type { GitRepoState } from "../gen";
import { statusItems } from "../registry";
import { refreshStatusBar } from "../shell/statusbar";
import { showGit } from "./commands";
import { gitStore } from "./store";
import { pillSummary } from "./text";

/** The git summary of the status pill ("✓", "↑2 ↓1", "⚠ conflict"); a click opens the Git view (Settings → Git for a problem of the notes folder's backup). */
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
    onClick: () => {
      // The notes folder's backup lives in Settings → Git, not in the Git tab.
      const issue = (r: GitRepoState): boolean => !!r.error || r.merging || r.conflicts.length > 0;
      const repos = gitStore().repos();
      const backup = repos.find((r) => r.root === "");
      if (backup && issue(backup) && !repos.some((r) => r.root !== "" && issue(r))) void import("../views/settings/view").then((m) => m.openSettings("git"));
      else showGit();
    },
  });
  gitStore().subscribe(refreshStatusBar);
}
