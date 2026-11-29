import type { GitFile } from "../gen/GitFile";
import type { GitFlag } from "../gen/GitFlag";
import type { GitRepoState } from "../gen/GitRepoState";
import { onVaultChange } from "../app-state";
import { dispatch, onCoreEvent } from "../ipc";

/** The git state of the vault (D28-D40): the repositories the core reports, kept current by `gitStatus` events. */
export interface GitDeps {
  status(): Promise<GitRepoState[]>;
}

export const defaultGitDeps: GitDeps = {
  async status() {
    const r = await dispatch({ type: "gitStatus" });
    if (r.type !== "gitStatus") throw new Error(`unexpected reply: ${r.type}`);
    return r.data.repos;
  },
};

type Listener = () => void;

/** A path inside a repository. */
export interface RepoPath {
  repo: GitRepoState;
  /** Path relative to the repository. */
  rel: string;
}

/** Vault path of a repository file. */
export function vaultPath(repo: { root: string }, rel: string): string {
  return repo.root === "" ? rel : `${repo.root}/${rel}`;
}

/** One-letter code of a file flag (M, A, D, R, T, U, ?). */
export function flagLetter(f: GitFlag): string {
  switch (f) {
    case "modified":
      return "M";
    case "added":
      return "A";
    case "deleted":
      return "D";
    case "renamed":
      return "R";
    case "typeChange":
      return "T";
    case "conflicted":
      return "U";
    case "untracked":
      return "?";
    default:
      return "";
  }
}

export class GitStore {
  private list: GitRepoState[] = [];
  private readonly listeners = new Set<Listener>();
  private offs: (() => void)[] = [];
  private seq = 0;

  constructor(private readonly deps: GitDeps = defaultGitDeps) {}

  repos(): GitRepoState[] {
    return this.list;
  }

  /** The repository that holds the vault path `path` (the deepest one), with the path inside it. */
  locate(path: string): RepoPath | null {
    let best: RepoPath | null = null;
    for (const repo of this.list) {
      const r = repo.root;
      const rel = r === "" ? path : path.startsWith(r + "/") ? path.slice(r.length + 1) : null;
      if (rel === null || rel === "") continue;
      if (!best || r.length > best.repo.root.length) best = { repo, rel };
    }
    return best;
  }

  /** The file entry for the vault path `path`, if the repository reports it as changed. */
  fileOf(path: string): { repo: GitRepoState; file: GitFile } | null {
    const at = this.locate(path);
    const file = at?.repo.files.find((f) => f.path === at.rel);
    return at && file ? { repo: at.repo, file } : null;
  }

  /** The conflict state of `path`: its repository when the merge in progress lists the file. */
  conflictOf(path: string): RepoPath | null {
    const at = this.locate(path);
    return at && at.repo.conflicts.includes(at.rel) ? at : null;
  }

  /** The repo with a merge in progress (the one of `path` first). */
  merging(path?: string | null): GitRepoState | null {
    const mine = path ? this.locate(path)?.repo : undefined;
    if (mine?.merging) return mine;
    return this.list.find((r) => r.merging) ?? null;
  }

  /** The repository of the vault itself. */
  vaultRepo(): GitRepoState | null {
    return this.list.find((r) => r.root === "") ?? null;
  }

  subscribe(f: Listener): () => void {
    this.listeners.add(f);
    return () => void this.listeners.delete(f);
  }

  set(repos: GitRepoState[]): void {
    const same = JSON.stringify(repos) === JSON.stringify(this.list);
    this.list = repos;
    if (!same) for (const f of [...this.listeners]) f();
  }

  async refresh(): Promise<void> {
    const seq = ++this.seq;
    try {
      const repos = await this.deps.status();
      if (seq === this.seq) this.set(repos);
    } catch {
      /* no vault or no git: keep what we have */
    }
  }

  /** Follows `gitStatus` events and vault changes (idempotent). */
  start(): void {
    if (this.offs.length) return;
    this.offs.push(
      onCoreEvent((e) => {
        if (e.type === "gitStatus") {
          this.seq++;
          this.set(e.data.repos);
        }
      }),
      onVaultChange(() => void this.refresh()),
    );
    void this.refresh();
  }

  stop(): void {
    for (const f of this.offs) f();
    this.offs = [];
  }
}

let shared: GitStore | null = null;

/** The app-wide store (created and started on first use). */
export function gitStore(): GitStore {
  if (!shared) {
    shared = new GitStore();
    shared.start();
  }
  return shared;
}

/** Test hook: replaces the app-wide store. */
export function setGitStore(s: GitStore | null): void {
  shared?.stop();
  shared = s;
}

/** Name of the upstream the repo merges (`origin/<branch>`); the remote name is not reported by the core. */
export function upstreamName(repo: GitRepoState): string {
  return repo.branch ? `origin/${repo.branch}` : "the upstream";
}

/** "↑2 ↓1" (empty when level). */
export function aheadBehind(repo: GitRepoState): string {
  return [repo.ahead > 0 ? `↑${repo.ahead}` : "", repo.behind > 0 ? `↓${repo.behind}` : ""].filter(Boolean).join(" ");
}
