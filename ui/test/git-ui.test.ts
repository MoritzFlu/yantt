// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { DirEntry } from "../src/gen";
import type { GitRepoState } from "../src/gen/GitRepoState";
import { ExplorerTree } from "../src/views/explorer";
import { ChangesStore } from "../src/notes/changes";
import { GitView, type GitScope, type GitViewDeps } from "../src/views/git";
import { GitStore, setGitStore, upstreamName } from "../src/git/store";
import { pillSummary } from "../src/git/text";
import { registerGitStatusItem } from "../src/git/status";
import { registerGitCommands, completeMerge, promptMessage } from "../src/git/commands";
import { renderStatusBar } from "../src/shell/statusbar";
import { commands, statusItems } from "../src/registry";
import { setInvoke } from "../src/ipc";

const repo = (over: Partial<GitRepoState> = {}): GitRepoState => ({
  root: "",
  mode: "backup",
  kind: "plain",
  branch: "main",
  upstream: "origin/main",
  ahead: 0,
  behind: 0,
  files: [],
  folders: null,
  metadata: "full",
  busy: false,
  error: null,
  conflicts: [],
  merging: false,
  ...over,
});
const store = (repos: GitRepoState[]): GitStore => {
  const s = new GitStore({ status: async () => repos });
  s.set(repos);
  return s;
};
const tick = (): Promise<void> => new Promise((r) => setTimeout(r, 0));
const e = (path: string, isDir = false): DirEntry => ({ path, name: path.split("/").pop()!, isDir });

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("Explorer badges and dots", () => {
  const FS: Record<string, DirEntry[]> = { "": [e("papers", true), e("n.md"), e("m.md"), e("u.md")], papers: [e("papers/p.md")] };
  function mk(repos: GitRepoState[], openGit = vi.fn()) {
    const root = document.createElement("div");
    document.body.append(root);
    const git = store(repos);
    const tree = new ExplorerTree(root, {
      list: async (d) => FS[d ?? ""] ?? [],
      open: vi.fn(),
      git: () => git,
      openGit,
      changes: () => new ChangesStore({ changed: async () => ({ notes: [], indexing: false }), markSeen: async () => undefined }),
    });
    return { root, tree, git, openGit };
  }
  const row = (root: HTMLElement, path: string): HTMLElement => root.querySelector<HTMLElement>(`[data-path="${path}"]`)!;

  it("dots files M / A / ? / U by role with an explaining tooltip, and folders with changes", async () => {
    const { root, tree } = mk([
      repo({
        files: [
          { path: "n.md", flag: "modified" },
          { path: "m.md", flag: "untracked" },
          { path: "u.md", flag: "conflicted" },
          { path: "papers/p.md", flag: "added" },
        ],
      }),
    ]);
    await tree.load();
    await tick();
    const dot = (p: string): HTMLElement => row(root, p).querySelector<HTMLElement>(".y-git-dot")!;
    expect(dot("n.md").textContent).toBe("M");
    expect(dot("n.md").dataset.flag).toBe("modified");
    expect(dot("n.md").title).toMatch(/Modified since the last commit.*backup commits it after 5 minutes idle/i);
    expect(dot("m.md").textContent).toBe("?");
    expect(dot("u.md").textContent).toBe("U");
    expect(dot("u.md").title).toMatch(/Merge conflict/);
    expect(dot("papers").dataset.flag).toBe("child");
    expect(dot("n.md").getAttribute("aria-label")).toBe(dot("n.md").title);
  });

  it("dots follow store changes without piling up", async () => {
    const { root, tree, git } = mk([repo()]);
    await tree.load();
    expect(root.querySelector(".y-git-dot")).toBeNull();
    git.set([repo({ files: [{ path: "n.md", flag: "modified" }], mode: "shared" })]);
    git.set([repo({ files: [{ path: "n.md", flag: "modified" }], mode: "shared", ahead: 1 })]);
    await tick();
    expect(row(root, "n.md").querySelectorAll(".y-git-dot").length).toBe(1);
    expect(row(root, "n.md").querySelector<HTMLElement>(".y-git-dot")!.title).toMatch(/Commit it in the Git view/);
    git.set([repo()]);
    await tick();
    expect(root.querySelector(".y-git-dot")).toBeNull();
  });

  it("a repository root folder gets an icon after its name that names the branch and opens the Git view", async () => {
    const { root, tree, git, openGit } = mk([
      repo({ root: "papers", mode: "shared", kind: "plain", branch: "master" }),
      repo({ root: "", mode: "backup" }),
    ]);
    await tree.load();
    const icons = [...root.querySelectorAll<HTMLElement>(".y-git-repo-icon")];
    expect(icons.length).toBe(1); // the vault's own repository has no folder row
    const i = icons[0]!;
    expect(i.closest<HTMLElement>("[data-path]")!.dataset.path).toBe("papers");
    expect(i.previousElementSibling!.classList.contains("y-tree-name")).toBe(true);
    expect(i.title).toBe("Git repository \u00b7 master \u00b7 shared \u00b7 metadata full");
    expect(i.querySelectorAll("svg").length).toBe(1);
    expect(root.querySelector(".y-git-badge, .y-git-roots")).toBeNull();
    const sharedIcon = i.dataset.icon;
    i.click();
    expect(openGit).toHaveBeenCalledTimes(1);
    expect(row(root, "papers").getAttribute("aria-expanded")).toBe("false"); // the click does not toggle the folder
    // a backup uses another icon and tooltip; the icon follows the store and goes with the repository
    git.set([repo({ root: "papers", mode: "backup", branch: "main" })]);
    await tick();
    const j = root.querySelector<HTMLElement>(".y-git-repo-icon")!;
    expect(j.title).toBe("Git repository \u00b7 main \u00b7 backup \u00b7 metadata full");
    expect(j.dataset.icon).not.toBe(sharedIcon);
    git.set([]);
    await tick();
    expect(root.querySelector(".y-git-repo-icon")).toBeNull();
  });

  it("plain files and non-repository folders get no repository icon", async () => {
    const { root, tree } = mk([repo({ root: "other" })]);
    await tree.load();
    expect(root.querySelector(".y-git-repo-icon")).toBeNull();
  });
});

describe("Git view", () => {
  /** The notes folder's own repository (root "") is shown by the backup panel only; the Git tab shows the nested ones. */
  function mk(repos: GitRepoState[], over: Partial<GitViewDeps> = {}, scope: GitScope = repos.every((r) => r.root === "") ? "backup" : "context") {
    const git = store(repos);
    const calls: string[] = [];
    const ok = (name: string) => async (...a: unknown[]): Promise<string | null> => {
      calls.push(`${name}:${a.join(",")}`);
      return null;
    };
    const deps: GitViewDeps = {
      store: () => git,
      open: (p) => void calls.push(`open:${p}`),
      fetch: ok("fetch"),
      pull: ok("pull"),
      push: ok("push"),
      commit: ok("commit"),
      enableBackup: ok("backup"),
      completeMerge: (r) => void calls.push(`complete:${r.root}`),
      abortMerge: (r) => void calls.push(`abort:${r.root}`),
      ...over,
    };
    const view = new GitView(deps, scope);
    const host = document.createElement("div");
    document.body.append(host);
    view.mount(host);
    return { view, host, git, calls };
  }
  const q = <T extends HTMLElement>(h: HTMLElement, sel: string): T => h.querySelector<T>(sel)!;
  const btnOf = (h: HTMLElement, label: string): HTMLButtonElement => [...h.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label)!;

  it("shows status line, kind explanation and the changes; a click opens the file", () => {
    const { host, calls } = mk([repo({ root: "papers", mode: "shared", ahead: 2, files: [{ path: "a.md", flag: "modified" }, { path: "b.md", flag: "untracked" }, { path: "x.log", flag: "ignored" }] })]);
    expect(host.textContent).toMatch(/main · ↑2 · 2 changes/);
    expect(host.textContent).toMatch(/Shared repository: nothing is committed or pushed unless you do it here/);
    const rows = host.querySelectorAll<HTMLElement>(".y-git-file");
    expect(rows.length).toBe(2);
    rows[0]!.click();
    expect(calls).toContain("open:papers/a.md");
  });

  it("commits with Ctrl+Enter and the button; clears the box; needs a message", async () => {
    const { host, calls } = mk([repo({ mode: "shared", files: [{ path: "a.md", flag: "modified" }] })]);
    const msg = q<HTMLTextAreaElement>(host, ".y-git-commit");
    expect(btnOf(host, "Commit").disabled).toBe(true);
    msg.value = "fix text";
    msg.dispatchEvent(new Event("input"));
    expect(btnOf(host, "Commit").disabled).toBe(false);
    msg.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", ctrlKey: true, bubbles: true }));
    await tick();
    expect(calls).toContain("commit:,fix text");
    expect(msg.value).toBe("");
  });

  it("keeps the typed message across status updates", () => {
    const { host, git } = mk([repo({ mode: "shared", files: [{ path: "a.md", flag: "modified" }] })]);
    const msg = q<HTMLTextAreaElement>(host, ".y-git-commit");
    msg.value = "draft";
    git.set([repo({ mode: "shared", ahead: 1, files: [{ path: "a.md", flag: "modified" }] })]);
    expect(q<HTMLTextAreaElement>(host, ".y-git-commit")).toBe(msg);
    expect(msg.value).toBe("draft");
  });

  it("Fetch, Pull and Push call the core for the repo; Push is disabled with a reason when behind", async () => {
    const { host, git, calls } = mk([repo({ root: "papers", mode: "shared", behind: 2 })]);
    expect(btnOf(host, "Push").disabled).toBe(true);
    expect(btnOf(host, "Push").title).toMatch(/remote has 2 new commits. Pull first/);
    expect(host.textContent).toMatch(/Push is off: the remote has 2 new commits. Pull first./);
    btnOf(host, "Fetch").click();
    btnOf(host, "Pull").click();
    await tick();
    expect(calls).toEqual(["fetch:papers", "pull:papers"]);
    git.set([repo({ root: "papers", mode: "shared", ahead: 1 })]);
    expect(btnOf(host, "Push").disabled).toBe(false);
    btnOf(host, "Push").click();
    await tick();
    expect(calls.at(-1)).toBe("push:papers");
  });

  it("disables the buttons while git is running and shows the last error", () => {
    const { host } = mk([repo({ busy: true, error: "push rejected" })]);
    for (const l of ["Fetch", "Pull", "Push"]) expect(btnOf(host, l).disabled).toBe(true);
    expect(q(host, ".y-git-error").textContent).toBe("push rejected");
    expect(host.textContent).toMatch(/git is running/);
  });

  it("merge in progress: conflicts block completing; abort and complete reach the handlers", () => {
    const { host, git, calls } = mk([repo({ mode: "shared", merging: true, conflicts: ["a.md"], files: [{ path: "a.md", flag: "conflicted" }] })]);
    expect(q(host, ".y-git-status").textContent).toMatch(/Merge in progress — 1 conflicted file left/);
    expect(btnOf(host, "Complete merge…").disabled).toBe(true);
    git.set([repo({ mode: "shared", merging: true, conflicts: [], files: [{ path: "a.md", flag: "added" }] })]);
    expect(btnOf(host, "Complete merge…").disabled).toBe(false);
    btnOf(host, "Complete merge…").click();
    btnOf(host, "Abort merge").click();
    expect(calls).toEqual(["complete:", "abort:"]);
  });

  it("backup switch: explanation, enabling, errors; hidden once backup is on", async () => {
    const { host, git, calls } = mk([], { enableBackup: async () => "the notes folder is not a git repository" });
    expect(host.textContent).toMatch(/not a git repository yet/);
    expect(host.textContent).toMatch(/Shared repositories are never committed or pushed automatically/);
    btnOf(host, "Set up backup (git init if needed)").click();
    await tick();
    expect(host.textContent).toMatch(/not a git repository/);
    git.set([repo()]);
    expect(btnOf(host, "Enable backup").hidden).toBe(true);
    expect(host.textContent).toMatch(/Backup is on/);
    void calls;
  });

  it("a repository error is one sentence with git's words under Details; a missing identity shows the form", async () => {
    const calls: string[] = [];
    const { host, git } = mk([repo({ mode: "backup", conflicts: [], merging: false, files: [], error: "The remote has newer commits than yours. Pull first, then push again.\n\n! [rejected] main -> main (fetch first)" })], {
      setIdentity: async (root, n, e) => (calls.push(`id:${root}:${n}:${e}`), null),
    });
    const err = q(host, ".y-git-error");
    expect(err.firstChild!.textContent).toBe("The remote has newer commits than yours. Pull first, then push again.");
    expect(err.querySelector("details summary")!.textContent).toBe("Details");
    expect(err.querySelector("details")!.textContent).toContain("fetch first");
    expect(err.textContent).not.toMatch(/Some\(|timed out: false/);
    expect(q(host, ".y-git-identity").hidden).toBe(true);
    git.set([repo({ mode: "backup", conflicts: [], merging: false, files: [], error: "Git needs your name and e-mail (user.name is not set). Set them in the Git view." })]);
    const form = q(host, ".y-git-identity");
    expect(form.hidden).toBe(false);
    const [name, email] = [...form.querySelectorAll("input")];
    name!.value = "Ada";
    email!.value = "ada@example.com";
    btnOf(host, "Save for this repository").click();
    await tick();
    expect(calls).toEqual(["id::Ada:ada@example.com"]);
  });

  it("the Git tab shows the Context note's repository, never the backup; a toggle shows all", () => {
    let path: string | null = "papers/ch1.md";
    const ctx = new Set<() => void>();
    const { host } = mk([repo(), repo({ root: "papers", mode: "shared" }), repo({ root: "data", mode: "shared" })], {
      contextPath: () => path,
      onContextChange: (f) => (ctx.add(f), () => void ctx.delete(f)),
    });
    const roots = (): string[] => [...host.querySelectorAll<HTMLElement>(".y-git-repo")].map((e) => e.dataset.root!);
    expect(roots()).toEqual(["papers"]);
    expect(host.querySelector(".y-git-backup")).toBeNull();
    btnOf(host, "Show all repositories (2)").click();
    expect(roots()).toEqual(["papers", "data"]);
    btnOf(host, "Show only this note's repository").click();
    // A note of the notes folder itself: no repository, a way to all of them.
    path = "inbox.md";
    ctx.forEach((f) => f());
    expect(roots()).toEqual([]);
    expect(host.textContent).toMatch(/This note is not in a repository/);
    expect(btnOf(host, "Show all repositories (2)")).toBeTruthy();
    // Nothing open: every nested repository.
    path = null;
    ctx.forEach((f) => f());
    expect(roots()).toEqual(["papers", "data"]);
  });

  it("the backup panel shows only the notes folder's repository", () => {
    const { host } = mk([repo(), repo({ root: "papers", mode: "shared" })], {}, "backup");
    expect([...host.querySelectorAll<HTMLElement>(".y-git-repo")].map((e) => e.dataset.root)).toEqual([""]);
    expect(host.querySelector(".y-git-backup")).not.toBeNull();
  });

  it("the remote address is set from the backup section", async () => {
    const calls: string[] = [];
    const { host } = mk([repo({ conflicts: [], merging: false, files: [] })], { setRemote: async (u) => (calls.push(u), null) });
    const input = q<HTMLInputElement>(host, '.y-git-backup input[aria-label="Remote address"]');
    input.value = "git@example.org:me/notes.git";
    btnOf(host, "Set remote").click();
    await tick();
    expect(calls).toEqual(["git@example.org:me/notes.git"]);
    expect(input.value).toBe("");
  });
});

describe("status pill", () => {
  it("names the upstream as git reports it", () => {
    expect(upstreamName(repo({ upstream: "overleaf/master" }))).toBe("overleaf/master");
    expect(upstreamName(repo({ upstream: null }))).toBe("origin/main");
  });
  it("summarises", () => {
    expect(pillSummary([])).toBeNull();
    expect(pillSummary([repo()])!.text).toBe("✓");
    expect(pillSummary([repo({ ahead: 2, behind: 1 })])!.text).toBe("↑2 ↓1");
    expect(pillSummary([repo({ files: [{ path: "a", flag: "modified" }] })])!.text).toBe("1 changed");
    expect(pillSummary([repo({ conflicts: ["a.md"], merging: true }), repo({ root: "x", ahead: 3 })])!.text).toBe("⚠ conflict");
    expect(pillSummary([repo({ error: "boom" })])!.state).toBe("error");
  });

  it("renders as a status item, updates with the store and opens the Git view on click", () => {
    const s = store([repo({ ahead: 2, behind: 1 })]);
    setGitStore(s);
    registerGitStatusItem();
    const pill = document.createElement("div");
    renderStatusBar(pill);
    const item = pill.querySelector<HTMLElement>('[data-id="git"]')!;
    expect(item.textContent).toBe("↑2 ↓1");
    expect(item.title).toMatch(/Click to open the Git view/);
    s.set([repo({ conflicts: ["a.md"], merging: true })]);
    expect(pill.querySelector('[data-id="git"]')!.textContent).toBe("⚠ conflict");
    expect(pill.querySelector<HTMLElement>('[data-id="git"]')!.dataset.state).toBe("conflict");
    s.set([]);
    expect(pill.querySelector('[data-id="git"]')!.textContent).toBe("");
    statusItems.unregister("git");
    setGitStore(null);
  });
});

describe("commands", () => {
  it("Complete Merge is enabled only when no conflicts are left; Abort when merging", () => {
    const s = store([repo({ mode: "shared", merging: true, conflicts: ["a.md"] })]);
    setGitStore(s);
    registerGitCommands();
    const complete = commands.get("git.complete")!;
    const abort = commands.get("git.abort")!;
    expect(complete.title).toBe("Git: Complete Merge…");
    expect(complete.when!()).toBe(false);
    expect(abort.when!()).toBe(true);
    s.set([repo({ mode: "shared", merging: true, conflicts: [] })]);
    expect(complete.when!()).toBe(true);
    s.set([repo()]);
    expect(abort.when!()).toBe(false);
    setGitStore(null);
  });

  it("completeMerge asks for the message of a shared repo and sends it", async () => {
    const sent: unknown[] = [];
    setInvoke(async (_c, a) => {
      sent.push((a as { cmd: { type: string } }).cmd);
      return { type: "gitStatus", data: { repos: [] } };
    });
    setGitStore(store([]));
    const p = completeMerge(repo({ mode: "shared", merging: true }));
    const input = document.querySelector<HTMLInputElement>(".y-modal input")!;
    expect(input.value).toBe("Merge origin/main");
    input.value = "Merge remote edits";
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await p;
    expect(sent.filter((c) => (c as { type: string }).type.startsWith("git"))).toEqual([{ type: "gitCompleteMerge", data: { root: "", message: "Merge remote edits" } }]);
    setGitStore(null);
  });

  it("completeMerge of a backup repo uses the default message without asking", async () => {
    const sent: unknown[] = [];
    setInvoke(async (_c, a) => {
      sent.push((a as { cmd: { type: string } }).cmd);
      return { type: "gitStatus", data: { repos: [] } };
    });
    setGitStore(store([]));
    await completeMerge(repo({ merging: true }));
    expect(sent.filter((c) => (c as { type: string }).type.startsWith("git"))).toEqual([{ type: "gitCompleteMerge", data: { root: "", message: "Merge origin/main" } }]);
    setGitStore(null);
  });

  it("promptMessage resolves null on cancel", async () => {
    const p = promptMessage("Message", "x");
    document.querySelector<HTMLInputElement>(".y-modal input")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(await p).toBeNull();
  });
});
