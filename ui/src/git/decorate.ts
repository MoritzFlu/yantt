import type { GitFlag } from "../gen/GitFlag";
import type { GitRepoState } from "../gen/GitRepoState";
import { icon } from "../shell/icons";
import { flagLetter, vaultPath, type GitStore } from "./store";
import { explainFlag, modeIcon } from "./text";

/** A folder holding a changed file gets a muted dot ("child") so changes are visible in collapsed folders. */
function changedPaths(store: GitStore): { files: Map<string, { flag: GitFlag; why: string }>; dirs: Set<string> } {
  const files = new Map<string, { flag: GitFlag; why: string }>();
  const dirs = new Set<string>();
  for (const repo of store.repos()) {
    for (const f of repo.files) {
      if (f.flag === "ignored") continue;
      const p = vaultPath(repo, f.path);
      files.set(p, { flag: f.flag, why: explainFlag(f.flag, repo) });
      for (let i = p.lastIndexOf("/"); i > 0; i = p.lastIndexOf("/", i - 1)) dirs.add(p.slice(0, i));
    }
  }
  return { files, dirs };
}

/**
 * Dots on the rows of `root` (elements with `data-path`): M / A / ? / U for files, a muted dot for
 * folders that contain changes. Idempotent: an up-to-date row is not touched (safe from a mutation observer).
 */
export function decorateGit(root: HTMLElement, store: GitStore, open: () => void = () => {}): void {
  const { files, dirs } = changedPaths(store);
  const repos = new Map(store.repos().filter((r) => r.root !== "").map((r) => [r.root, r]));
  for (const row of root.querySelectorAll<HTMLElement>("[data-path]")) {
    const path = row.dataset.path!;
    markRepoRoot(row, row.dataset.dir ? repos.get(path) : undefined, open);
    const f = row.dataset.dir ? undefined : files.get(path);
    const child = !f && (row.dataset.dir ? dirs.has(path) : false);
    const flag = f ? f.flag : child ? "child" : "";
    const old = row.querySelector<HTMLElement>(":scope > .y-git-dot");
    if (!flag) {
      old?.remove();
      continue;
    }
    const text = f ? flagLetter(f.flag) || "•" : "•";
    const why = f ? f.why : "Contains changes that git has not committed yet.";
    if (old && old.dataset.flag === flag && old.textContent === text && old.getAttribute("aria-label") === why) continue;
    const dot = old ?? document.createElement("span");
    dot.className = "y-git-dot";
    dot.dataset.flag = flag;
    dot.textContent = text;
    dot.title = why;
    dot.setAttribute("role", "img");
    dot.setAttribute("aria-label", why);
    if (!old) row.append(dot);
  }
}

/**
 * A small icon after the folder name of a repository root: the people icon for a shared repository,
 * a branch for a backup. It names the branch and opens the Git view. Idempotent.
 */
function markRepoRoot(row: HTMLElement, repo: GitRepoState | undefined, open: () => void): void {
  const old = row.querySelector<HTMLButtonElement>(":scope > .y-git-repo-icon");
  if (!repo) {
    old?.remove();
    return;
  }
  const kind = repo.kind === "overleaf" ? "Overleaf project" : repo.mode === "shared" ? "shared" : "backup";
  const name = icon(repo.kind === "plain" && repo.mode === "backup" ? "gitBranch" : modeIcon(repo), 13);
  const conflict = repo.conflicts.length > 0 || repo.merging;
  const tip = ["Git repository", repo.branch ?? "", kind, `metadata ${repo.metadata}`, conflict ? "merge conflicts" : ""].filter(Boolean).join(" \u00b7 ");
  const state = conflict ? "conflict" : repo.error ? "error" : "ok";
  if (old && old.title === tip && old.dataset.state === state && old.dataset.icon === name) return;
  const b: HTMLButtonElement = old ?? document.createElement("button");
  b.type = "button";
  b.className = "y-git-repo-icon";
  b.tabIndex = -1;
  b.dataset.state = state;
  b.dataset.icon = name;
  b.dataset.mode = repo.mode;
  b.dataset.metadata = repo.metadata;
  b.title = tip;
  b.setAttribute("aria-label", `${tip}. Open the Git view`);
  b.innerHTML = name;
  if (!old) {
    b.addEventListener("click", (e) => {
      e.stopPropagation();
      open();
    });
    b.addEventListener("dblclick", (e) => e.stopPropagation());
    row.querySelector(":scope > .y-tree-name")?.after(b);
  }
}
