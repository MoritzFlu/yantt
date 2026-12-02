import "../styles/git.css";
import { contextPath, mountContextHeader, onContextChange, type ContextHeader } from "./context-header";
import type { GitFile } from "../gen/GitFile";
import type { GitRepoState } from "../gen/GitRepoState";
import { views, type View } from "../registry";
import { icon } from "../shell/icons";
import { toast, toastError } from "../shell/toast";
import { abortMerge, completeMerge } from "../git/commands";
import * as actions from "../git/actions";
import { aheadBehind, flagLetter, gitStore, vaultPath, type GitStore } from "../git/store";
import { enableBackupFlow } from "../git/setup";
import { explainFlag, explainRepo, isIdentityError, listedFiles, modeIcon, modeName, repoName, splitError, summary } from "../git/text";

export interface GitViewDeps {
  store(): GitStore;
  open(path: string): void;
  /** Each returns an error text or null. */
  fetch(root: string): Promise<string | null>;
  pull(root: string): Promise<string | null>;
  push(root: string): Promise<string | null>;
  commit(root: string, message: string): Promise<string | null>;
  enableBackup(): Promise<string | null>;
  setRemote?(url: string): Promise<string | null>;
  setIdentity?(root: string, name: string, email: string): Promise<string | null>;
  completeMerge(repo: GitRepoState): Promise<void> | void;
  abortMerge(repo: GitRepoState): void;
  /** The note the Context tabs refer to (null: none) and its change events. */
  contextPath?(): string | null;
  onContextChange?(f: () => void): () => void;
}

/**
 * What a Git view shows: "context" (the Git tab) the nested repository of the Context note (or all of them),
 * never the notes folder's own backup; "backup" (Settings → Git) only that backup with its switch and remote.
 */
export type GitScope = "context" | "backup";

const defaultDeps: GitViewDeps = {
  store: gitStore,
  open: (p) => void import("./editor").then((m) => m.openNote(p)),
  fetch: actions.gitFetch,
  pull: (r) => actions.gitPull(r),
  push: actions.gitPush,
  commit: actions.gitCommit,
  enableBackup: () => enableBackupFlow(),
  setRemote: actions.gitSetRemote,
  setIdentity: actions.gitSetIdentity,
  completeMerge,
  abortMerge: (r) => abortMerge(r),
  contextPath,
  onContextChange,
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
  private readonly identity = el("div", "y-git-identity");
  private readonly nameIn = el("input", "y-git-field");
  private readonly emailIn = el("input", "y-git-field");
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
    this.identity.hidden = true;
    this.nameIn.placeholder = "Your name";
    this.nameIn.setAttribute("aria-label", "Your name");
    this.emailIn.placeholder = "you@example.com";
    this.emailIn.setAttribute("aria-label", "Your e-mail");
    const save = button("Save for this repository", "Writes user.name and user.email into this repository's own git config", () => void this.saveIdentity());
    this.identity.append(el("div", "y-git-note", "Git needs your name and e-mail to commit. They are saved in this repository only."), this.nameIn, this.emailIn, save);
    this.el.append(this.head, this.status, this.kindNote, merge, this.files, this.msg, commit, sync, this.note, this.identity, this.error);
  }

  private async saveIdentity(): Promise<void> {
    const f = this.deps.setIdentity;
    if (!f) return;
    const e = await f(this.repo.root, this.nameIn.value, this.emailIn.value);
    if (e) toastError(`Identity not saved: ${splitError(e).sentence}`);
    else toast("Identity saved. Commit again.");
  }

  /** The error line: one sentence, git's own words folded under "Details". */
  private showError(msg: string | null): void {
    this.error.replaceChildren();
    this.identity.hidden = !isIdentityError(msg);
    if (!msg) return;
    const { sentence, details } = splitError(msg);
    this.error.append(sentence);
    if (details) {
      const d = document.createElement("details");
      const sum = document.createElement("summary");
      sum.textContent = "Details";
      d.append(sum, document.createTextNode(details));
      this.error.append(d);
    }
  }

  private async run(what: string, f: () => Promise<string | null>): Promise<void> {
    const e = await f();
    if (e) toastError(`${what} failed: ${splitError(e).sentence}`);
  }

  private async commit(): Promise<void> {
    const message = this.msg.value.trim();
    if (!message || this.commitBtn.disabled) return;
    const e = await this.deps.commit(this.repo.root, message);
    if (e) toastError(`Commit failed: ${splitError(e).sentence}`);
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
    this.showError(repo.error);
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
  private remoteRow = el("div", "y-git-actions");
  private remoteIn = el("input", "y-git-field");
  private empty = el("div", "y-git-note", "No git repository found in this vault.");
  /** Context scope: the note's own repository is not narrowed down to. */
  private showAll = false;
  private readonly scopeRow = el("div", "y-git-scope");
  private readonly scopeNote = el("span", "y-git-note");
  private readonly scopeBtn = el("button", "y-git-link");
  private offContext: (() => void) | null = null;

  private header: ContextHeader | null = null;

  constructor(
    private readonly deps: GitViewDeps = defaultDeps,
    private readonly scope: GitScope = "context",
  ) {}

  mount(host: HTMLElement): void {
    const root = el("div", "y-git");
    root.setAttribute("aria-label", "Git");
    this.root = root;
    this.backupBtn = button("Enable backup", "Commit the notes folder after 5 minutes idle and push it", () => void this.enableBackup());
    this.remoteIn.placeholder = "Remote address, e.g. git@github.com:me/notes.git";
    this.remoteIn.setAttribute("aria-label", "Remote address");
    this.remoteIn.addEventListener("keydown", (e) => {
      if (e.key === "Enter") void this.setRemote();
    });
    this.remoteRow.append(this.remoteIn, button("Set remote", "Point origin at this address; the first push then sets the upstream", () => void this.setRemote()));
    this.backup.append(el("div", "y-git-head", "Vault backup"), this.backupNote, this.backupBtn, this.remoteRow, this.backupError);
    this.scopeBtn.type = "button";
    this.scopeBtn.addEventListener("click", () => {
      this.showAll = !this.showAll;
      this.render();
    });
    this.scopeRow.append(this.scopeNote, this.scopeBtn);
    if (this.scope === "backup") {
      this.empty.textContent = "The notes folder is not a git repository yet.";
      root.append(this.list, this.backup);
    } else root.append(this.scopeRow, this.list);
    host.appendChild(root);
    if (this.scope === "context") {
      this.header = mountContextHeader(host);
      this.offContext = this.deps.onContextChange?.(() => this.render()) ?? null;
    }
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
    this.offContext?.();
    this.offContext = null;
    this.root?.remove();
    this.root = null;
  }

  state(): unknown {
    return null;
  }

  private showBackupError(msg: string | null): void {
    this.backupError.replaceChildren();
    if (msg) this.backupError.append(splitError(msg).sentence);
  }

  private async enableBackup(): Promise<void> {
    this.showBackupError(null);
    const e = await this.deps.enableBackup();
    if (e && e !== "Cancelled.") this.showBackupError(e);
  }

  private async setRemote(): Promise<void> {
    const url = this.remoteIn.value.trim();
    const f = this.deps.setRemote;
    if (!url || !f) return;
    this.showBackupError(null);
    const e = await f(url);
    if (e) this.showBackupError(e);
    else {
      toast("Remote set. The next backup or push sets the upstream.");
      this.remoteIn.value = "";
    }
  }

  /** The repositories to show, and why the list is narrowed (null: it is not). */
  private shown(): { repos: GitRepoState[]; nested: number; narrowed: string | null } {
    const store = this.deps.store();
    const all = store.repos();
    if (this.scope === "backup") return { repos: all.filter((r) => r.root === ""), nested: 0, narrowed: null };
    const nested = all.filter((r) => r.root !== "");
    const path = this.deps.contextPath?.() ?? null;
    if (this.showAll || path === null) return { repos: nested, nested: nested.length, narrowed: null };
    const mine = store.locate(path)?.repo;
    if (mine && mine.root !== "") return { repos: [mine], nested: nested.length, narrowed: `Repository of ${path.slice(path.lastIndexOf("/") + 1)}.` };
    return { repos: [], nested: nested.length, narrowed: "This note is not in a repository." };
  }

  private render(): void {
    if (!this.root) return;
    const { repos, nested, narrowed } = this.shown();
    if (this.scope === "context") {
      const path = this.deps.contextPath?.() ?? null;
      this.scopeRow.hidden = path === null || nested === 0;
      this.scopeNote.textContent = this.showAll ? "All repositories." : (narrowed ?? "");
      this.scopeBtn.textContent = this.showAll ? "Show only this note's repository" : `Show all repositories (${nested})`;
      this.empty.textContent = nested === 0 ? "No repositories in this notes folder. The notes folder's own backup is in Settings → Git." : "";
    }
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
    this.list.replaceChildren(...(repos.length ? repos.map((r) => this.sections.get(r.root)!.el) : this.empty.textContent ? [this.empty] : []));
    if (this.scope !== "backup") return;
    const v = repos.find((r) => r.root === "");
    const on = v?.mode === "backup" && v.kind === "plain";
    this.backupBtn.hidden = on;
    this.backupBtn.textContent = v ? "Enable backup" : "Set up backup (git init if needed)";
    this.remoteRow.hidden = !v;
    this.backupNote.textContent = on
      ? "Backup is on: changes in the notes folder are committed after 5 minutes idle and pushed to its remote. A conflicting pull stops the push and is resolved in the notes."
      : v
        ? "Backup is off for the notes folder. Turn it on to commit it after 5 minutes idle and push it to its remote. Shared repositories are never committed or pushed automatically."
        : "Backup is off. Turn it on to commit the notes folder after 5 minutes idle and push it to its remote; this also creates the git repository if there is none (you can set a remote address afterwards). Shared repositories are never committed or pushed automatically.";
  }
}

/** The notes folder's backup panel for Settings → Git; returns a dispose. */
export function mountBackupPanel(host: HTMLElement, deps: GitViewDeps = defaultDeps): () => void {
  const v = new GitView(deps, "backup");
  v.mount(host);
  return () => v.dispose();
}

export function registerGitView(deps: GitViewDeps = defaultDeps): void {
  if (!views.has("git")) views.register("git", () => new GitView(deps));
}
