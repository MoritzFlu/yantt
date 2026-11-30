import "../styles/git.css";
import { mountContextHeader, type ContextHeader } from "./context-header";
import type { GitFile } from "../gen/GitFile";
import type { GitRepoState } from "../gen/GitRepoState";
import { views, type View } from "../registry";
import { icon } from "../shell/icons";
import { toastError } from "../shell/toast";
import { abortMerge, completeMerge } from "../git/commands";
import * as actions from "../git/actions";
import { aheadBehind, flagLetter, gitStore, vaultPath, type GitStore } from "../git/store";
import { explainFlag, explainRepo, listedFiles, modeIcon, modeName, repoName, summary } from "../git/text";

export interface GitViewDeps {
  store(): GitStore;
  open(path: string): void;
  /** Each returns an error text or null. */
  fetch(root: string): Promise<string | null>;
  pull(root: string): Promise<string | null>;
  push(root: string): Promise<string | null>;
  commit(root: string, message: string): Promise<string | null>;
  enableBackup(): Promise<string | null>;
  completeMerge(repo: GitRepoState): Promise<void> | void;
  abortMerge(repo: GitRepoState): void;
}

const defaultDeps: GitViewDeps = {
  store: gitStore,
  open: (p) => void import("./editor").then((m) => m.openNote(p)),
  fetch: actions.gitFetch,
  pull: (r) => actions.gitPull(r),
  push: actions.gitPush,
  commit: actions.gitCommit,
  enableBackup: actions.gitEnableBackup,
  completeMerge,
  abortMerge: (r) => abortMerge(r),
};

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

function button(label: string, title: string, run: () => void): HTMLButtonElement {
  const b = el("button", "y-git-btn", label);
  b.type = "button";
  b.title = title;
  b.addEventListener("click", run);
  return b;
}

/** One repository: status line, changed files, commit box and the fetch / pull / push buttons. */
class Section {
  readonly el = el("section", "y-git-repo");
  private readonly head = el("div", "y-git-head");
  private readonly status = el("div", "y-git-status");
  private readonly kindNote = el("div", "y-git-note");
  private readonly files = el("div", "y-git-files");
  private readonly msg = el("textarea", "y-git-commit");
  private readonly commitBtn: HTMLButtonElement;
  private readonly fetchBtn: HTMLButtonElement;
  private readonly pullBtn: HTMLButtonElement;
  private readonly pushBtn: HTMLButtonElement;
  private readonly completeBtn: HTMLButtonElement;
  private readonly abortBtn: HTMLButtonElement;
  private readonly note = el("div", "y-git-note");
  private readonly error = el("div", "y-git-error");
  private repo!: GitRepoState;

  constructor(private readonly deps: GitViewDeps, root: string) {
    this.el.dataset.root = root;
    this.el.setAttribute("aria-label", root === "" ? "Vault repository" : `Repository ${root}`);
    this.msg.rows = 2;
    this.msg.placeholder = "Commit message (Ctrl+Enter commits)";
    this.msg.setAttribute("aria-label", "Commit message");
    this.msg.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
        e.preventDefault();
        void this.commit();
      }
    });
    this.msg.addEventListener("input", () => this.refreshButtons());
    this.commitBtn = button("Commit", "Commit all changes with this message (Ctrl+Enter)", () => void this.commit());
    this.fetchBtn = button("Fetch", "Look for new commits on the remote without changing your files", () => void this.run("Fetch", () => this.deps.fetch(root)));
    this.pullBtn = button("Pull", "Bring in the remote changes; conflicts are resolved in the notes", () => void this.run("Pull", () => this.deps.pull(root)));
    this.pushBtn = button("Push", "Send your commits to the remote", () => void this.run("Push", () => this.deps.push(root)));
    this.completeBtn = button("Complete merge…", "Commit the merge once no conflicts are left", () => void this.deps.completeMerge(this.repo));
    this.abortBtn = button("Abort merge", "Throw the merge away and return to how the files were before the pull", () => this.deps.abortMerge(this.repo));
    const sync = el("div", "y-git-actions");
    sync.append(this.fetchBtn, this.pullBtn, this.pushBtn);
    const merge = el("div", "y-git-actions");
    merge.dataset.role = "merge";
    merge.append(this.completeBtn, this.abortBtn);
    const commit = el("div", "y-git-actions");
    commit.append(this.commitBtn);
    this.el.append(this.head, this.status, this.kindNote, merge, this.files, this.msg, commit, sync, this.note, this.error);
  }

  private async run(what: string, f: () => Promise<string | null>): Promise<void> {
    const e = await f();
    if (e) toastError(`${what} failed: ${e}`);
  }

  private async commit(): Promise<void> {
    const message = this.msg.value.trim();
    if (!message || this.commitBtn.disabled) return;
    const e = await this.deps.commit(this.repo.root, message);
    if (e) toastError(`Commit failed: ${e}`);
    else this.msg.value = "";
    this.refreshButtons();
  }

  update(repo: GitRepoState): void {
    this.repo = repo;
    const focused = (document.activeElement as HTMLElement | null)?.dataset?.file;
    this.head.replaceChildren(
      Object.assign(el("span", "y-git-mode"), { innerHTML: icon(modeIcon(repo), 14), title: modeName(repo) }),
      el("span", "", repoName(repo)),
      el("span", "y-git-note", modeName(repo)),
    );
    const conflicts = repo.conflicts.length;
    this.status.dataset.state = conflicts > 0 ? "conflict" : "ok";
    this.status.textContent = repo.merging
      ? conflicts > 0
        ? `Merge in progress — ${conflicts} conflicted file${conflicts === 1 ? "" : "s"} left`
        : "Merge in progress — all conflicts resolved, complete the merge"
      : repo.busy
        ? "git is running…"
        : summary(repo);
    this.kindNote.textContent = explainRepo(repo);
    this.el.querySelector<HTMLElement>('[data-role="merge"]')!.hidden = !repo.merging;
    this.completeBtn.disabled = repo.busy || conflicts > 0;
    this.completeBtn.title = conflicts > 0 ? "Resolve every conflicted file first (Mark resolved)" : "Commit the merge";
    this.files.replaceChildren(...listedFiles(repo).map((f) => this.row(repo, f)));
    if (focused) this.files.querySelector<HTMLElement>(`[data-file="${CSS.escape(focused)}"]`)?.focus();
    this.error.textContent = repo.error ?? "";
    this.refreshButtons();
  }

  private row(repo: GitRepoState, f: GitFile): HTMLElement {
    const b = el("button", "y-git-file");
    b.type = "button";
    b.dataset.file = f.path;
    const dot = el("span", "y-git-dot", flagLetter(f.flag));
    dot.dataset.flag = f.flag;
    b.append(dot, el("span", "", f.path));
    const why = explainFlag(f.flag, repo);
    b.title = `${f.path} — ${why}`;
    b.setAttribute("aria-description", why);
    b.addEventListener("click", () => this.deps.open(vaultPath(repo, f.path)));
    return b;
  }

  private refreshButtons(): void {
    const r = this.repo;
    const idle = !r.busy;
    this.fetchBtn.disabled = !idle;
    this.pullBtn.disabled = !idle || (r.merging && r.conflicts.length > 0);
    const behind = r.behind > 0;
    this.pushBtn.disabled = !idle || behind || r.merging;
    const reason = r.merging
      ? "Push is off while a merge is in progress."
      : behind
        ? `Push is off: the remote has ${r.behind} new commit${r.behind === 1 ? "" : "s"}. Pull first.`
        : "";
    this.pushBtn.title = reason || "Send your commits to the remote";
    this.note.textContent = reason || (aheadBehind(r) ? `${r.ahead} commit${r.ahead === 1 ? "" : "s"} not pushed yet.` : "");
    const dirty = listedFiles(r).length > 0 || r.merging;
    this.commitBtn.disabled = !idle || this.msg.value.trim() === "" || !dirty || r.conflicts.length > 0;
    this.commitBtn.textContent = r.merging ? "Commit merge" : "Commit";
  }
}

/** Git view: a section per repository and the backup switch of the vault. */
export class GitView implements View {
  readonly id = "git";
  private root: HTMLElement | null = null;
  private off: (() => void) | null = null;
  private readonly sections = new Map<string, Section>();
  private readonly list = el("div", "y-git-list");
  private backup = el("div", "y-git-backup");
  private backupNote = el("div", "y-git-note");
  private backupBtn!: HTMLButtonElement;
  private backupError = el("div", "y-git-error");
  private empty = el("div", "y-git-note", "No git repository found in this vault.");

  private header: ContextHeader | null = null;

  constructor(private readonly deps: GitViewDeps = defaultDeps) {}

  mount(host: HTMLElement): void {
    const root = el("div", "y-git");
    root.setAttribute("aria-label", "Git");
    this.root = root;
    this.backupBtn = button("Enable backup", "Commit the notes folder after 5 minutes idle and push it", () => void this.enableBackup());
    this.backup.append(el("div", "y-git-head", "Vault backup"), this.backupNote, this.backupBtn, this.backupError);
    root.append(this.list, this.backup);
    host.appendChild(root);
    this.header = mountContextHeader(host);
    const store = this.deps.store();
    this.off = store.subscribe(() => this.render());
    this.render();
  }

  dispose(): void {
    this.header?.dispose();
    this.header?.el.remove();
    this.header = null;
    this.off?.();
    this.off = null;
    this.root?.remove();
    this.root = null;
  }

  state(): unknown {
    return null;
  }

  private async enableBackup(): Promise<void> {
    this.backupError.textContent = "";
    const e = await this.deps.enableBackup();
    if (e) this.backupError.textContent = e;
  }

  private render(): void {
    if (!this.root) return;
    const repos = this.deps.store().repos();
    const keep = new Set(repos.map((r) => r.root));
    for (const [k, s] of this.sections) {
      if (!keep.has(k)) {
        s.el.remove();
        this.sections.delete(k);
      }
    }
    for (const r of repos) {
      let s = this.sections.get(r.root);
      if (!s) {
        s = new Section(this.deps, r.root);
        this.sections.set(r.root, s);
      }
      s.update(r);
    }
    this.list.replaceChildren(...(repos.length ? repos.map((r) => this.sections.get(r.root)!.el) : [this.empty]));
    const v = repos.find((r) => r.root === "");
    const on = v?.mode === "backup" && v.kind === "plain";
    this.backupBtn.hidden = on;
    this.backupNote.textContent = on
      ? "Backup is on: changes in the notes folder are committed after 5 minutes idle and pushed to its remote. A conflicting pull stops the push and is resolved in the notes."
      : v
        ? "Backup is off for the notes folder. Turn it on to commit it after 5 minutes idle and push it to its remote. Shared repositories are never committed or pushed automatically."
        : "Backup is off. Turn it on to commit the notes folder after 5 minutes idle and push it to its remote; the folder must already be a git repository (git init, and add a remote to back up elsewhere). Shared repositories are never committed or pushed automatically.";
  }
}

export function registerGitView(deps: GitViewDeps = defaultDeps): void {
  if (!views.has("git")) views.register("git", () => new GitView(deps));
}
