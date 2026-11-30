import type { GitFile } from "../gen/GitFile";
import type { GitRepoState } from "../gen/GitRepoState";
import { appState } from "../app-state";
import type { IconName } from "../shell/icons";
import { aheadBehind, flagLetter } from "./store";

/** "Backup", "Shared" or "Overleaf". */
export function modeName(r: GitRepoState): string {
  return r.kind === "overleaf" ? "Overleaf" : r.mode === "backup" ? "Backup" : "Shared";
}

export function modeIcon(r: GitRepoState): IconName {
  return r.kind === "overleaf" ? "leaf" : r.mode === "backup" ? "archive" : "users";
}

/** Folder name of the repository (the vault's name for the vault itself). */
export function repoName(r: GitRepoState): string {
  if (r.root !== "") return r.root;
  const v = appState.vault;
  return (v ? v.split("/").filter(Boolean).pop() : null) ?? "vault";
}

const real = (r: GitRepoState): GitFile[] => r.files.filter((f) => f.flag !== "ignored");

/** Files of the repo worth listing (ignored ones left out), conflicts first. */
export function listedFiles(r: GitRepoState): GitFile[] {
  return real(r).sort((a, b) => Number(b.flag === "conflicted") - Number(a.flag === "conflicted") || a.path.localeCompare(b.path));
}

/** One line of state: "main · ↑2 ↓1 · 3 changes". */
export function summary(r: GitRepoState): string {
  const parts: string[] = [];
  if (r.branch) parts.push(r.branch);
  const ab = aheadBehind(r);
  if (ab) parts.push(ab);
  const n = real(r).length;
  parts.push(n === 0 ? "no changes" : `${n} change${n === 1 ? "" : "s"}`);
  return parts.join(" · ");
}

/** What the repository kind means for the user (tooltip and Git view; D38 style: what it is and what happens next). */
export function explainRepo(r: GitRepoState): string {
  if (r.kind === "overleaf") return "Overleaf project: nothing is sent automatically. Pull to bring in changes, commit and push to send yours.";
  if (r.mode === "backup") return "Backup repository: changes are committed and pushed automatically after 5 minutes idle.";
  return "Shared repository: nothing is committed or pushed unless you do it here.";
}

/** Why a file has a dot: what the state is and what happens to it. */
export function explainFlag(flag: GitFile["flag"], r: GitRepoState): string {
  const next = r.mode === "backup" && r.kind === "plain" ? " The backup commits it after 5 minutes idle." : " Commit it in the Git view.";
  switch (flag) {
    case "modified":
      return `Modified since the last commit.${next}`;
    case "added":
      return `Staged as new.${next}`;
    case "untracked":
      return `Not tracked by git yet.${next}`;
    case "deleted":
      return `Deleted since the last commit.${next}`;
    case "renamed":
      return `Renamed since the last commit.${next}`;
    case "typeChange":
      return `File type changed since the last commit.${next}`;
    case "conflicted":
      return "Merge conflict: open the note and choose mine or theirs for each conflict, then Mark resolved.";
    default:
      return "";
  }
}

/** The pill's text for all repositories, its state (for the colour) and a tooltip; null when there is no repository. */
export function pillSummary(repos: GitRepoState[]): { text: string; state: "ok" | "changed" | "sync" | "conflict" | "error" | "busy"; title: string } | null {
  if (repos.length === 0) return null;
  const title = repos.map((r) => `${repoName(r)}: ${summary(r)}${r.merging ? " · merge in progress" : ""}${r.error ? ` · ${r.error}` : ""}`).join("\n");
  const conflicts = repos.reduce((n, r) => n + r.conflicts.length, 0);
  if (conflicts > 0 || repos.some((r) => r.merging)) return { text: "⚠ conflict", state: "conflict", title };
  if (repos.some((r) => r.error)) return { text: "⚠ git error", state: "error", title };
  if (repos.some((r) => r.busy)) return { text: "git…", state: "busy", title };
  const ahead = repos.reduce((n, r) => n + r.ahead, 0);
  const behind = repos.reduce((n, r) => n + r.behind, 0);
  if (ahead || behind) return { text: aheadBehind({ ahead, behind } as GitRepoState), state: "sync", title };
  const changed = repos.reduce((n, r) => n + real(r).length, 0);
  if (changed) return { text: `${changed} changed`, state: "changed", title };
  return { text: "✓", state: "ok", title };
}

export { flagLetter };

/** A git error as the core sends it: one sentence, then (after a blank line) git's own words. */
export function splitError(msg: string): { sentence: string; details: string | null } {
  const i = msg.indexOf("\n\n");
  if (i < 0) return { sentence: msg.trim(), details: null };
  return { sentence: msg.slice(0, i).trim(), details: msg.slice(i + 2).trim() || null };
}

/** The core's messages about a missing git identity start with this (the Git view then offers a form). */
export const IDENTITY_MARK = "Git needs your name and e-mail";

export const isIdentityError = (msg: string | null | undefined): boolean => !!msg && msg.startsWith(IDENTITY_MARK);
