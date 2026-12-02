import { activeEditor, lastFocusedPath } from "../editor/controllers";
import { explainConflictAt, gotoNextConflict, conflictMode } from "../editor/conflict";
import { commands } from "../registry";
import { getDockApi } from "../shell/api";
import { ensurePanel } from "../shell/dock";
import { showModal } from "../shell/overlay";
import { openQuickInput } from "../shell/quickinput";
import { toast, toastError } from "../shell/toast";
import { gitAbortMerge, gitCompleteMerge, gitFetch, gitPull, gitPush } from "./actions";
import { contextPath } from "../views/context-header";
import { addRepositoryFlow, editFoldersFlow, editRepositoryFlow } from "./repodialog";
import { enableBackupFlow } from "./setup";
import { splitError } from "./text";
import { gitStore, upstreamName } from "./store";
import type { GitRepoState } from "../gen/GitRepoState";

/** Shows the Context bar with the Git tab. */
export function showGit(): void {
  const api = getDockApi();
  if (!api) return;
  const panel = ensurePanel(api, "git");
  if (!panel) return;
  panel.group.api.setVisible(true);
  panel.api.setActive();
}

/**
 * The repository a command without an argument acts on: the one merging, else the Context note's (the one the
 * Git tab shows; it follows the pin), else the vault's.
 */
export function targetRepo(): GitRepoState | null {
  const s = gitStore();
  const path = contextPath() ?? activeEditor()?.path ?? lastFocusedPath();
  return s.merging(path) ?? (path ? s.locate(path)?.repo : undefined) ?? s.vaultRepo() ?? s.repos()[0] ?? null;
}

const repoLabel = (r: GitRepoState): string => (r.root === "" ? "the vault" : r.root);

/** Asks for a text; resolves null when cancelled. */
export function promptMessage(title: string, initial: string, root: HTMLElement = document.body): Promise<string | null> {
  return new Promise((resolve) => {
    const body = document.createElement("div");
    const input = document.createElement("input");
    input.type = "text";
    input.className = "y-namefield-input";
    input.value = initial;
    input.setAttribute("aria-label", title);
    body.append(input);
    let done = false;
    const finish = (close: () => void, v: string | null): void => {
      if (done) return;
      done = true;
      close();
      resolve(v);
    };
    let closeModal: () => void = () => {};
    const submit = (): void => {
      const v = input.value.trim();
      if (v) finish(closeModal, v);
    };
    closeModal = showModal(
      {
        title,
        body,
        actions: [
          { label: "Cancel", run: (close) => finish(close, null) },
          { label: "OK", primary: true, run: () => submit() },
        ],
      },
      root,
    );
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        submit();
      } else if (e.key === "Escape") {
        e.preventDefault();
        finish(closeModal, null);
      }
    });
    input.focus();
    input.select();
  });
}

/** Completes the merge of `repo` (a message is asked for shared repositories; backups merge with the default). */
export async function completeMerge(repo: GitRepoState): Promise<void> {
  const def = `Merge ${upstreamName(repo)}`;
  const message = repo.mode === "shared" ? await promptMessage("Merge commit message", def) : def;
  if (message === null) return;
  const e = await gitCompleteMerge(repo.root, message);
  if (e) toastError(`Merge not completed: ${splitError(e).sentence}`);
  else toast("Merge completed");
}

/** Aborts the merge after asking (the files go back to how they were before the pull). */
export function abortMerge(repo: GitRepoState, root: HTMLElement = document.body): void {
  const body = document.createElement("p");
  body.textContent = `Abort the merge in ${repoLabel(repo)}? The files return to how they were before the pull; text you resolved so far is dropped.`;
  showModal(
    {
      title: "Abort merge",
      body,
      actions: [
        { label: "Cancel", run: (close) => close() },
        {
          label: "Abort merge",
          primary: true,
          run: async (close) => {
            close();
            const e = await gitAbortMerge(repo.root);
            if (e) toastError(`Merge not aborted: ${splitError(e).sentence}`);
            else toast("Merge aborted");
          },
        },
      ],
    },
    root,
  );
}

const inConflict = (): boolean => {
  const c = activeEditor();
  return !!c && conflictMode(c.view.state);
};
const mergeReady = (): boolean => !!gitStore().repos().find((r) => r.merging && r.conflicts.length === 0);

/** Repositories whose folders can be selected: the nested plain ones (not the notes folder, not Overleaf). */
export const sparseRepos = (): GitRepoState[] => gitStore().repos().filter((r) => r.root !== "" && r.kind === "plain");

/** The nested repositories (not the notes folder's own). */
export const nestedRepos = (): GitRepoState[] => gitStore().repos().filter((r) => r.root !== "");

/** The repository "Edit Repository" acts on: the active note's if nested, the only one, else the user picks. */
export function chooseNestedRepo(pick: (repos: GitRepoState[]) => Promise<GitRepoState | null> = pickRepoFromList): Promise<GitRepoState | null> {
  const all = nestedRepos();
  if (all.length <= 1) return Promise.resolve(all[0] ?? null);
  const t = targetRepo();
  const mine = t && all.find((r) => r.root === t.root);
  return mine ? Promise.resolve(mine) : pick(all);
}

/** The repository "Edit Folder Selection" acts on: the active note's if it has one, the only one, else the user picks. */
export function chooseSparseRepo(pick: (repos: GitRepoState[]) => Promise<GitRepoState | null> = pickRepoFromList): Promise<GitRepoState | null> {
  const all = sparseRepos();
  if (all.length <= 1) return Promise.resolve(all[0] ?? null);
  const t = targetRepo();
  const mine = t && all.find((r) => r.root === t.root);
  return mine ? Promise.resolve(mine) : pick(all);
}

function pickRepoFromList(repos: GitRepoState[]): Promise<GitRepoState | null> {
  return new Promise((resolve) => {
    let picked = false;
    const close = openQuickInput({
      placeholder: "Repository",
      items: () => repos.map((r) => ({ id: r.root, label: r.root, data: r })),
      onPick: (item) => {
        picked = true;
        resolve(item.data as GitRepoState);
      },
    });
    void close;
    // Escape closes the box without a pick.
    const check = setInterval(() => {
      if (!document.querySelector(".y-qi-backdrop")) {
        clearInterval(check);
        if (!picked) resolve(null);
      }
    }, 100);
  });
}

let registered = false;

/** Registers the Git commands (idempotent). */
export function registerGitCommands(): void {
  if (registered) return;
  registered = true;
  const reg = (id: string, title: string, run: () => void | Promise<void>, when?: () => boolean): void => {
    if (commands.has(id)) return;
    commands.register(id, { id, title, run, ...(when ? { when } : {}) });
  };
  const op = (f: (root: string) => Promise<string | null>, done: string, fail: string) => async (): Promise<void> => {
    const r = targetRepo();
    if (!r) return void toast("No git repository in this vault");
    const e = await f(r.root);
    if (e) toastError(`${fail}: ${splitError(e).sentence}`);
    else toast(done);
  };
  reg("git.next", "Git: Next Conflict", () => void (activeEditor() && gotoNextConflict(activeEditor()!.view)), inConflict);
  reg("git.mine", "Git: Take Mine", () => void activeEditor()?.take("mine"), inConflict);
  reg("git.theirs", "Git: Take Theirs", () => void activeEditor()?.take("theirs"), inConflict);
  reg("git.explain", "Git: Explain Conflict at Cursor", () => void (activeEditor() && explainConflictAt(activeEditor()!.view)), inConflict);
  reg("git.resolved", "Git: Mark Resolved", () => void activeEditor()?.markResolved(), inConflict);
  reg("git.complete", "Git: Complete Merge…", async () => {
    const r = gitStore().repos().find((x) => x.merging && x.conflicts.length === 0);
    if (r) await completeMerge(r);
  }, mergeReady);
  reg("git.abort", "Git: Abort Merge", () => {
    const r = gitStore().merging(activeEditor()?.path);
    if (r) abortMerge(r);
  }, () => gitStore().merging() !== null);
  reg("git.enableBackup", "Git: Enable Backup", async () => {
    const e = await enableBackupFlow();
    if (e === "Cancelled.") return;
    if (e) toastError(`Backup not enabled: ${splitError(e).sentence}`);
    else toast("Backup enabled: changes are committed after 5 minutes idle");
  }, () => gitStore().vaultRepo()?.mode !== "backup");
  reg("git.addRepo", "Git: Add Repository…", () => addRepositoryFlow());
  reg("git.editSparse", "Git: Edit Folder Selection…", async () => {
    const r = await chooseSparseRepo();
    if (r) await editFoldersFlow(r.root);
  }, () => sparseRepos().length > 0);
  reg("git.editRepo", "Git: Edit Repository…", async () => {
    const r = await chooseNestedRepo();
    if (r) await editRepositoryFlow(r.root);
  }, () => nestedRepos().length > 0);
  reg("git.stripMetadata", "Git: Strip YANTT Metadata…", async () => {
    const r = await chooseNestedRepo();
    if (r) await import("./strip").then((m) => m.stripMetadataFlow(r));
  }, () => nestedRepos().length > 0);
  reg("git.fetch", "Git: Fetch", op(gitFetch, "Fetched", "Fetch failed"));
  reg("git.pull", "Git: Pull", op((r) => gitPull(r), "Pulled", "Pull failed"));
  reg("git.push", "Git: Push", op(gitPush, "Pushed", "Push failed"));
  reg("view.git", "View: Show Git", showGit);
}
