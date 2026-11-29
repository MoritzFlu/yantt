import type { GitFlag } from "../gen/GitFlag";
import { icon } from "../shell/icons";
import { aheadBehind, flagLetter, vaultPath, type GitStore } from "./store";
import { explainFlag, explainRepo, modeIcon, modeName, repoName, summary } from "./text";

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
export function decorateGit(root: HTMLElement, store: GitStore): void {
  const { files, dirs } = changedPaths(store);
  for (const row of root.querySelectorAll<HTMLElement>("[data-path]")) {
    const path = row.dataset.path!;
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
 * One line per repository above the tree: mode icon, name, branch, ahead/behind and a conflict
 * marker. A click or Enter opens the Git view (`open`). Rebuilt only when the text changes.
 */
export function renderRoots(el: HTMLElement, store: GitStore, open: () => void): void {
  const repos = store.repos();
  const key = JSON.stringify(repos.map((r) => [r.root, r.mode, r.kind, r.branch, r.ahead, r.behind, r.conflicts.length, r.merging, r.error, r.files.length]));
  if (el.dataset.key === key) return;
  el.dataset.key = key;
  el.replaceChildren(
    ...repos.map((r) => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "y-git-badge";
      b.dataset.root = r.root;
      const conflict = r.conflicts.length > 0 || r.merging;
      b.dataset.state = conflict ? "conflict" : r.error ? "error" : "ok";
      const parts = [repoName(r), r.branch ?? "", aheadBehind(r)].filter(Boolean);
      const mode = document.createElement("span");
      mode.innerHTML = icon(modeIcon(r), 14);
      const label = document.createElement("span");
      label.textContent = parts.join(" · ");
      b.append(mode, label);
      if (conflict) {
        const w = document.createElement("span");
        w.innerHTML = icon("alert", 14);
        b.append(w);
      }
      const tip = [`${modeName(r)} repository ${repoName(r)}: ${summary(r)}`, explainRepo(r), conflict ? "A merge has conflicts: resolve them in the notes." : "", r.error ?? ""].filter(Boolean).join("\n");
      b.title = `${tip}\nClick to open the Git view`;
      b.setAttribute("aria-label", tip.replace(/\n/g, ". "));
      b.addEventListener("click", open);
      return b;
    }),
  );
}
