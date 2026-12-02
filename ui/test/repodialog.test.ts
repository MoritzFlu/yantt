// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from "vitest";
import type { CoreEvent, GitRepoState, JobState } from "../src/gen";
import { emitCoreEvent, setInvoke } from "../src/ipc";
import { GitStore, setGitStore } from "../src/git/store";
import { chooseSparseRepo, registerGitCommands, sparseRepos } from "../src/git/commands";
import { addRepositoryFlow, editFoldersFlow, editRepositoryFlow, parseFolderText, slugFromUrl } from "../src/git/repodialog";
import { commands } from "../src/registry";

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

const tick = (): Promise<void> => new Promise((r) => setTimeout(r, 0));
async function waitFor<T>(f: () => T | null | undefined): Promise<T> {
  for (let i = 0; i < 200; i++) {
    const v = f();
    if (v) return v;
    await tick();
  }
  throw new Error("timed out waiting for the dialog");
}
const modal = (): Promise<HTMLElement> => waitFor(() => document.querySelector<HTMLElement>(".y-modal"));
const button = (m: HTMLElement, label: string): HTMLButtonElement => [...m.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === label)!;
const title = (): string | undefined => document.querySelector(".y-modal-title")?.textContent ?? undefined;
const nextModal = async (t: string): Promise<HTMLElement> => {
  await waitFor(() => title() === t);
  return document.querySelector<HTMLElement>(".y-modal")!;
};
const type = (input: HTMLInputElement | HTMLTextAreaElement, v: string): void => {
  input.value = v;
  input.dispatchEvent(new Event("input", { bubbles: true }));
};
const job = (id: number, state: JobState, detail: string | null = null): CoreEvent => ({ type: "job", data: { job: { id, kind: "repo", title: "t", state, detail } } });

type Sent = { type: string; data?: Record<string, unknown> };

/** A core that answers the repository commands; `script` decides what the jobs do. */
function core(script: Partial<Record<string, (data: Record<string, unknown>) => CoreEvent[]>>) {
  const sent: Sent[] = [];
  let next = 7;
  setInvoke(async (_c, args) => {
    const cmd = (args as { cmd: Sent }).cmd;
    sent.push(cmd);
    const events = script[cmd.type];
    if (cmd.type === "repoFolders") return { type: "repoFolders", data: { folders: ["a", "b", "c"], selected: ["a"] } };
    if (cmd.type === "overleafFolder") {
      const slug = String(cmd.data?.name ?? "").toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
      return { type: "overleafFolder", data: { folder: slug ? `overleaf/${slug}` : null } };
    }
    if (cmd.type === "gitStatus") return { type: "gitStatus", data: { repos: [] } };
    if (!events) return { type: "ok" };
    const id = next++;
    // The events may come before the reply that names the job.
    for (const e of events({ ...cmd.data, id })) emitCoreEvent(e);
    return { type: "jobStarted", data: { id } };
  });
  return sent;
}

beforeEach(() => {
  document.body.innerHTML = "";
  setGitStore(new GitStore({ status: async () => [] }));
});

describe("Git: Add Repository", () => {
  it("prepares the clone, lists the folders and finishes with the chosen ones", async () => {
    const sent = core({
      repoPrepare: (d) => [
        { type: "repoPrepared", data: { job: d.id as number, prepare: "abc123", folders: ["a", "b"], warning: null } },
        job(d.id as number, "done"),
      ],
      repoFinish: (d) => [{ type: "repoAdded", data: { job: d.id as number, path: "repos/data" } }, job(d.id as number, "done")],
    });
    const done = addRepositoryFlow();
    const m = await modal();
    const url = m.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!;
    type(url, "git@github.com:me/Data.git");
    expect(m.querySelector<HTMLInputElement>("input[aria-label='Folder in the notes folder']")!.value).toBe("repos/data");
    button(m, "Choose folders…").click();

    const m2 = await nextModal("Choose folders");
    const boxes = [...m2.querySelectorAll<HTMLInputElement>("input[type=checkbox]")];
    expect(boxes.map((b) => b.dataset.path)).toEqual(["a", "b"]);
    expect(boxes.every((b) => b.checked)).toBe(true);
    boxes[1]!.checked = false;
    boxes[1]!.dispatchEvent(new Event("change", { bubbles: true }));
    type(m2.querySelector<HTMLTextAreaElement>("textarea")!, "b/deep\n");
    expect(m2.querySelector<HTMLSelectElement>("select[aria-label='YANTT metadata in this repository']")!.value).toBe("");
    expect(button(m2, "Clone 2 folders")).toBeTruthy();
    button(m2, "Clone 2 folders").click();
    await done;

    const prep = sent.find((s) => s.type === "repoPrepare")!;
    expect(prep.data).toEqual({ url: "git@github.com:me/Data.git", dest: "repos/data", token: null });
    expect(sent.find((s) => s.type === "repoFinish")!.data).toEqual({ prepare: "abc123", mode: "shared", folders: ["a", "b/deep"], metadata: null });
    expect(document.querySelector(".y-modal")).toBeNull();
  });

  it("sends the token only when one is typed, and drops the clone when the dialog is cancelled", async () => {
    const sent = core({
      repoPrepare: (d) => [{ type: "repoPrepared", data: { job: d.id as number, prepare: "p1", folders: ["a"], warning: null } }, job(d.id as number, "done")],
    });
    const done = addRepositoryFlow();
    const m = await modal();
    type(m.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!, "https://h/x/y");
    type(m.querySelector<HTMLInputElement>("input[aria-label='Access token']")!, "tok");
    button(m, "Choose folders…").click();
    const m2 = await nextModal("Choose folders");
    button(m2, "Cancel").click();
    await done;
    expect(sent.find((s) => s.type === "repoPrepare")!.data!.token).toBe("tok");
    expect(sent.find((s) => s.type === "repoDiscard")!.data).toEqual({ prepare: "p1" });
    expect(sent.some((s) => s.type === "repoFinish")).toBe(false);
  });

  it("Back drops the clone and shows the form again with its values", async () => {
    const sent = core({
      repoPrepare: (d) => [{ type: "repoPrepared", data: { job: d.id as number, prepare: "p2", folders: ["a"], warning: null } }, job(d.id as number, "done")],
    });
    const done = addRepositoryFlow();
    const m = await modal();
    type(m.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!, "https://h/x/keep");
    button(m, "Choose folders…").click();
    const m2 = await nextModal("Choose folders");
    button(m2, "Back").click();
    const m3 = await nextModal("Add a git repository");
    expect(m3.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!.value).toBe("https://h/x/keep");
    expect(sent.some((s) => s.type === "repoDiscard")).toBe(true);
    button(m3, "Cancel").click();
    await done;
  });

  it("shows a failed clone in the form and lets the user fix the address", async () => {
    core({ repoPrepare: (d) => [job(d.id as number, "failed", "ssh could not log in: the key is not loaded (run ssh-add in a terminal)")] });
    const done = addRepositoryFlow();
    const m = await modal();
    type(m.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!, "git@h:x/y.git");
    button(m, "Clone everything").click();
    const m2 = await nextModal("Add a git repository");
    expect(m2.querySelector(".y-git-error")!.textContent).toMatch(/ssh-add/);
    expect(m2.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!.value).toBe("git@h:x/y.git");
    button(m2, "Cancel").click();
    await done;
  });

  it("Clone everything finishes without a folder list; Overleaf projects use their own command", async () => {
    const sent = core({
      repoPrepare: (d) => [{ type: "repoPrepared", data: { job: d.id as number, prepare: "p3", folders: ["a"], warning: null } }, job(d.id as number, "done")],
      repoFinish: (d) => [{ type: "repoAdded", data: { job: d.id as number, path: "repos/y" } }, job(d.id as number, "done")],
    });
    const done = addRepositoryFlow();
    const m = await modal();
    type(m.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!, "https://h/x/y");
    button(m, "Clone everything").click();
    await done;
    expect(sent.find((s) => s.type === "repoFinish")!.data).toEqual({ prepare: "p3", mode: "shared", folders: [], metadata: null });

    const ol = addRepositoryFlow();
    const m2 = await modal();
    const kind = m2.querySelector<HTMLSelectElement>("select[aria-label='Kind of repository']")!;
    kind.value = "overleaf";
    kind.dispatchEvent(new Event("change"));
    expect(button(m2, "Clone everything").hidden).toBe(true);
    type(m2.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!, "https://git.overleaf.com/abc");
    // The token is required.
    button(m2, "Add project").click();
    expect(m2.querySelector(".y-git-error")!.textContent).toMatch(/token/);
    type(m2.querySelector<HTMLInputElement>("input[aria-label='Access token']")!, "olp_x");
    button(m2, "Add project").click();
    await waitFor(() => sent.find((s) => s.type === "overleafAdd"));
    expect(sent.find((s) => s.type === "overleafAdd")!.data).toEqual({ url: "https://git.overleaf.com/abc", name: "", token: "olp_x" });
    await ol;
  });

  it("an Overleaf project goes into overleaf/<name> when it is named", async () => {
    const sent = core({});
    const ol = addRepositoryFlow();
    const m = await modal();
    const kind = m.querySelector<HTMLSelectElement>("select[aria-label='Kind of repository']")!;
    const name = m.querySelector<HTMLInputElement>("input[aria-label='Project name']")!;
    expect(name.closest<HTMLElement>(".y-repo-field")!.hidden).toBe(true);
    kind.value = "overleaf";
    kind.dispatchEvent(new Event("change"));
    expect(name.closest<HTMLElement>(".y-repo-field")!.hidden).toBe(false);
    type(m.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!, "https://git.overleaf.com/abc");
    type(m.querySelector<HTMLInputElement>("input[aria-label='Access token']")!, "olp_x");
    type(name, "Thesis: Ch. 2!");
    await waitFor(() => name.closest(".y-repo-field")!.textContent!.includes("overleaf/thesis-ch-2"));
    expect(sent.filter((s) => s.type === "overleafFolder").at(-1)!.data).toEqual({ name: "Thesis: Ch. 2!" });
    button(m, "Add project").click();
    await waitFor(() => sent.find((s) => s.type === "overleafAdd"));
    expect(sent.find((s) => s.type === "overleafAdd")!.data).toEqual({ url: "https://git.overleaf.com/abc", name: "Thesis: Ch. 2!", token: "olp_x" });
    await ol;
  });
  it("an Overleaf name is checked again on Add and refused while unchecked or failed", async () => {
    const sent = core({});
    const ol = addRepositoryFlow();
    const m = await modal();
    const kind = m.querySelector<HTMLSelectElement>("select[aria-label='Kind of repository']")!;
    kind.value = "overleaf";
    kind.dispatchEvent(new Event("change"));
    type(m.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!, "https://git.overleaf.com/abc");
    type(m.querySelector<HTMLInputElement>("input[aria-label='Access token']")!, "olp_x");
    const name = m.querySelector<HTMLInputElement>("input[aria-label='Project name']")!;
    // A name with no letter or digit, Add clicked before the answer came.
    type(name, "!!!");
    button(m, "Add project").click();
    await waitFor(() => m.querySelector(".y-git-error")!.textContent!.includes("letter or digit"));
    expect(sent.some((s) => s.type === "overleafAdd")).toBe(false);
    type(name, "Paper");
    button(m, "Add project").click();
    await waitFor(() => sent.find((s) => s.type === "overleafAdd"));
    expect(sent.find((s) => s.type === "overleafAdd")!.data).toEqual({ url: "https://git.overleaf.com/abc", name: "Paper", token: "olp_x" });
    await ol;
  });

  it("an Overleaf name whose check fails is refused", async () => {
    const sent = core({});
    const ol = addRepositoryFlow();
    const m = await modal();
    const kind = m.querySelector<HTMLSelectElement>("select[aria-label='Kind of repository']")!;
    kind.value = "overleaf";
    kind.dispatchEvent(new Event("change"));
    type(m.querySelector<HTMLInputElement>("input[aria-label='Repository address']")!, "https://git.overleaf.com/abc");
    type(m.querySelector<HTMLInputElement>("input[aria-label='Access token']")!, "olp_x");
    setInvoke(async (_c, args) => {
      const cmd = (args as { cmd: Sent }).cmd;
      sent.push(cmd);
      if (cmd.type === "overleafFolder") throw new Error("core gone");
      return { type: "ok" };
    });
    const name = m.querySelector<HTMLInputElement>("input[aria-label='Project name']")!;
    type(name, "Paper");
    button(m, "Add project").click();
    await waitFor(() => m.querySelector(".y-git-error")!.textContent!.includes("could not be checked"));
    expect(sent.some((s) => s.type === "overleafAdd")).toBe(false);
    button(m, "Cancel").click();
    expect(await ol).toBeUndefined();
  });
});

describe("Git: Edit Folder Selection", () => {
  it("ticks the checked-out folders, applies the change and reports what blocks a drop", async () => {
    let attempt = 0;
    const sent = core({
      repoSetFolders: (d) => (attempt++ === 0 ? [job(d.id as number, "failed", "cannot drop folders that contain local files: a/mine.md (commit, move or delete them first)")] : [job(d.id as number, "done")]),
    });
    const done = editFoldersFlow("repos/data");
    const m = await nextModal("Edit folder selection");
    const boxes = [...m.querySelectorAll<HTMLInputElement>("input[type=checkbox]")];
    expect(boxes.map((b) => [b.dataset.path, b.checked])).toEqual([
      ["a", true],
      ["b", false],
      ["c", false],
    ]);
    boxes[0]!.checked = false;
    boxes[2]!.checked = true;
    boxes[2]!.dispatchEvent(new Event("change", { bubbles: true }));
    button(m, "Apply").click();
    // The first attempt is refused: the dialog comes back with the reason and the user's ticks.
    const m2 = await waitFor(() => {
      const e = document.querySelector<HTMLElement>(".y-modal .y-git-error");
      return e?.textContent ? document.querySelector<HTMLElement>(".y-modal") : null;
    });
    expect(m2.querySelector(".y-git-error")!.textContent).toMatch(/a\/mine\.md/);
    expect([...m2.querySelectorAll<HTMLInputElement>("input[type=checkbox]")].map((b) => b.checked)).toEqual([false, false, true]);
    button(m2, "Apply").click();
    await done;
    const calls = sent.filter((s) => s.type === "repoSetFolders");
    expect(calls.map((c) => c.data)).toEqual([
      { root: "repos/data", folders: ["c"] },
      { root: "repos/data", folders: ["c"] },
    ]);
  });

  it("an empty selection means everything, and Cancel changes nothing", async () => {
    const sent = core({});
    const done = editFoldersFlow("r");
    const m = await nextModal("Edit folder selection");
    expect(m.textContent).toMatch(/whole repository|All|everything/i);
    button(m, "Cancel").click();
    await done;
    expect(sent.some((s) => s.type === "repoSetFolders")).toBe(false);
  });
});

describe("Git: Edit Repository", () => {
  const select = (m: HTMLElement, label: string): HTMLSelectElement => m.querySelector<HTMLSelectElement>(`select[aria-label='${label}']`)!;
  it("sends what the dialog showed with the new mode and level, after confirming backup", async () => {
    const sent = core({});
    setInvoke(async (_c, args) => {
      const cmd = (args as { cmd: Sent }).cmd;
      sent.push(cmd);
      return { type: "gitStatus", data: { repos: [] } };
    });
    const files = [{ path: "a.md", flag: "modified" as const }, { path: "b.md", flag: "untracked" as const }];
    const s = new GitStore({ status: async () => [] });
    s.set([repo(), repo({ root: "repos/d", mode: "shared", metadata: "minimal", files })]);
    setGitStore(s);
    const done = editRepositoryFlow("repos/d");
    const m = await nextModal("Edit repository");
    expect(select(m, "YANTT metadata in this repository").value).toBe("minimal");
    select(m, "How the repository is committed").value = "backup";
    select(m, "YANTT metadata in this repository").value = "off";
    button(m, "Apply").click();
    const c = await nextModal("Switch to backup?");
    expect(c.textContent).toContain("2 uncommitted changes");
    button(c, "Switch to backup").click();
    await done;
    expect(sent.find((x) => x.type === "repoEdit")!.data).toEqual({ root: "repos/d", expectMode: "shared", expectMetadata: "minimal", mode: "backup", metadata: "off" });
  });

  it("a new folder moves the repository first and shows a refusal in the dialog", async () => {
    const sent: Sent[] = [];
    let refuse = true;
    setInvoke(async (_c, args) => {
      const cmd = (args as { cmd: Sent }).cmd;
      sent.push(cmd);
      if (cmd.type === "repoMove" && refuse) throw { kind: "invalidPath", message: "taken exists already" };
      return { type: "gitStatus", data: { repos: [] } };
    });
    const s = new GitStore({ status: async () => [repo({ root: "overleaf/abc", mode: "shared", kind: "overleaf", metadata: "off" })] });
    s.set([repo({ root: "overleaf/abc", mode: "shared", kind: "overleaf", metadata: "off" })]);
    setGitStore(s);
    const done = editRepositoryFlow("overleaf/abc");
    let m = await nextModal("Edit repository");
    type(m.querySelector<HTMLInputElement>("input[aria-label='Folder in the notes folder']")!, "taken/");
    button(m, "Apply").click();
    await tick();
    m = await waitFor(() => (document.querySelector(".y-git-error")?.textContent?.includes("taken exists") ? document.querySelector<HTMLElement>(".y-modal") : null));
    refuse = false;
    type(m.querySelector<HTMLInputElement>("input[aria-label='Folder in the notes folder']")!, "papers/x");
    button(m, "Apply").click();
    await done;
    expect(sent.filter((x) => x.type === "repoMove").map((x) => x.data)).toEqual([
      { root: "overleaf/abc", to: "taken" },
      { root: "overleaf/abc", to: "papers/x" },
    ]);
    expect(sent.some((x) => x.type === "repoEdit")).toBe(false);
  });

  it("an Overleaf project keeps its mode and has no folder button", async () => {
    const s = new GitStore({ status: async () => [] });
    s.set([repo({ root: "overleaf/p", mode: "shared", kind: "overleaf", metadata: "off" })]);
    setGitStore(s);
    const done = editRepositoryFlow("overleaf/p");
    const m = await nextModal("Edit repository");
    expect(select(m, "How the repository is committed").disabled).toBe(true);
    expect(button(m, "Folders…")).toBeUndefined();
    button(m, "Cancel").click();
    await done;
  });
});

describe("commands and helpers", () => {
  it("registers both commands; Edit Folder Selection needs a nested plain repository", () => {
    registerGitCommands();
    expect(commands.get("git.addRepo")?.title).toBe("Git: Add Repository…");
    const edit = commands.get("git.editSparse")!;
    expect(edit.when?.()).toBe(false);
    setGitStore(new GitStore({ status: async () => [] }));
    const s = new GitStore({ status: async () => [] });
    s.set([repo(), repo({ root: "repos/a" }), repo({ root: "overleaf/p", kind: "overleaf" })]);
    setGitStore(s);
    expect(edit.when?.()).toBe(true);
    expect(sparseRepos().map((r) => r.root)).toEqual(["repos/a"]);
  });

  it("picks the repository of the active note, the only one, or asks", async () => {
    const s = new GitStore({ status: async () => [] });
    s.set([repo(), repo({ root: "repos/a" })]);
    setGitStore(s);
    expect((await chooseSparseRepo(async () => null))?.root).toBe("repos/a");
    s.set([repo(), repo({ root: "repos/a" }), repo({ root: "repos/b" })]);
    const asked: string[][] = [];
    const r = await chooseSparseRepo(async (all) => (asked.push(all.map((x) => x.root)), all[1]!));
    expect(asked).toEqual([["repos/a", "repos/b"]]);
    expect(r?.root).toBe("repos/b");
  });

  it("makes folder names and folder lists from what users type", () => {
    expect(slugFromUrl("git@github.com:me/Data.git")).toBe("data");
    expect(slugFromUrl("https://host/me/my notes/")).toBe("my-notes");
    expect(slugFromUrl("https://host/a/b.c.git")).toBe("b.c");
    expect(parseFolderText(" a/b/ \n./c, \n/d ")).toEqual(["a/b", "c", "d"]);
  });
});
