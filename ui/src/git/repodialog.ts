import type { GitMetadata, GitMode, GitRepoState } from "../gen";
import { dispatch } from "../ipc";
import { showModal } from "../shell/overlay";
import { toast, toastError } from "../shell/toast";
import { errorText } from "../util/error";
import { cancelJob, type JobResult, runJob, showProgress } from "./jobs";
import { gitStore } from "./store";
import { splitError } from "./text";

/** A folder name for a repository address: `git@host:me/notes.git` and `https://host/me/notes` both give `notes`. */
export function slugFromUrl(url: string): string {
  const last = url.trim().replace(/\/+$/, "").split(/[/:]/).pop() ?? "";
  return last.replace(/\.git$/i, "").toLowerCase().replace(/[^a-z0-9._-]+/g, "-").replace(/^[-.]+|-+$/g, "");
}

/** The folders typed in the free-text field: one path per line (or comma separated). */
export function parseFolderText(text: string): string[] {
  return text
    .split(/[\n,]/)
    .map((s) => s.trim().replace(/^\.?\/+/, "").replace(/\/+$/, ""))
    .filter((s) => s !== "");
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

function field(label: string, input: HTMLElement, note?: string): HTMLElement {
  const wrap = el("label", "y-repo-field");
  wrap.append(el("span", "y-repo-label", label), input);
  if (note) wrap.append(el("span", "y-git-note", note));
  return wrap;
}

function textInput(label: string, value = "", type = "text"): HTMLInputElement {
  const i = el("input", "y-git-remote");
  i.type = type;
  i.value = value;
  i.spellcheck = false;
  i.autocomplete = "off";
  i.setAttribute("aria-label", label);
  return i;
}

/** Shows an error text (sentence, details folded) in `box`. */
function showError(box: HTMLElement, message: string | null): void {
  box.textContent = "";
  if (!message) return;
  const { sentence, details } = splitError(message);
  box.append(document.createTextNode(sentence));
  if (details) {
    const d = el("details", "");
    d.append(el("summary", "", "Details"), document.createTextNode(details));
    box.append(d);
  }
}

interface Choice {
  folders: string[];
  /** Whether the user asked for a selection (otherwise: everything). */
  mode: GitMode;
  /** null: the default of the mode. */
  metadata: GitMetadata | null;
}

/** What each metadata level means, for the selectors and the badge. */
export const METADATA_TEXT: Record<GitMetadata, string> = {
  full: "Full: frontmatter in new notes, task ids and task fields",
  minimal: "Minimal: only what you add yourself (for repositories shared with people who use other editors)",
  off: "Off: no frontmatter or task fields at all",
};

/** The level a repository without a `metadata` key gets (`Metadata::default_for` in the core). */
export const METADATA_DEFAULT_TEXT = "Default: full for backup, minimal for shared, off for Overleaf";

/** The metadata selector; `withDefault` adds the default for the mode (value ""). */
export function metadataSelect(withDefault: boolean): HTMLSelectElement {
  const s = el("select", "y-git-remote y-repo-metadata");
  s.setAttribute("aria-label", "YANTT metadata in this repository");
  const opts: [string, string][] = withDefault ? [["", METADATA_DEFAULT_TEXT]] : [];
  for (const m of ["full", "minimal", "off"] as GitMetadata[]) opts.push([m, METADATA_TEXT[m]]);
  for (const [v, l] of opts) {
    const o = document.createElement("option");
    o.value = v;
    o.textContent = l;
    s.append(o);
  }
  return s;
}

/** The folder list of the second step and of "Edit Folder Selection": checkboxes and a field for deeper paths. */
function folderPicker(all: string[], selected: string[] | null): { node: HTMLElement; value(): string[]; onChange(f: () => void): void } {
  const node = el("div", "y-repo-folders");
  const list = el("div", "y-repo-list");
  list.setAttribute("role", "group");
  list.setAttribute("aria-label", "Folders");
  const sel = new Set(selected ?? all);
  const boxes: { path: string; box: HTMLInputElement }[] = [];
  for (const path of all) {
    const row = el("label", "y-repo-row");
    const box = el("input", "");
    box.type = "checkbox";
    box.checked = sel.has(path);
    box.setAttribute("data-path", path);
    row.append(box, el("span", "y-repo-name", path));
    list.append(row);
    boxes.push({ path, box });
  }
  if (all.length === 0) list.append(el("div", "y-git-note", "The repository has no folders; its files are checked out."));
  const tools = el("div", "y-repo-tools");
  const mk = (label: string, on: boolean): HTMLButtonElement => {
    const b = el("button", "y-git-btn", label);
    b.type = "button";
    b.addEventListener("click", () => {
      for (const x of boxes) x.box.checked = on;
      for (const f of changed) f();
    });
    return b;
  };
  tools.append(mk("Select all", true), mk("Select none", false));
  const more = el("textarea", "y-git-remote y-repo-more");
  more.rows = 2;
  more.spellcheck = false;
  more.placeholder = "Deeper folders, one per line, e.g. data/raw";
  more.setAttribute("aria-label", "Deeper folders");
  // Selected paths below the top level cannot be ticked: they go into the text field.
  more.value = (selected ?? []).filter((p) => !all.includes(p)).join("\n");
  const hint = el("div", "y-git-note");
  const changed: (() => void)[] = [];
  const value = (): string[] => {
    const v = boxes.filter((x) => x.box.checked).map((x) => x.path);
    // Everything ticked and nothing typed is the whole repository.
    const typed = parseFolderText(more.value);
    const out = [...v, ...typed.filter((t) => !v.includes(t))];
    return out.length === all.length && typed.length === 0 ? [] : out;
  };
  const refresh = (): void => {
    const n = value().length;
    hint.textContent = n === 0 ? "No folder selected, or all of them: the whole repository is checked out." : `${n} folder${n === 1 ? "" : "s"} selected. Files at the top level are always included.`;
  };
  changed.push(refresh);
  const update = (): void => {
    for (const f of changed) f();
  };
  list.addEventListener("change", update);
  more.addEventListener("input", update);
  refresh();
  node.append(list, tools, more, hint);
  return { node, value, onChange: (f) => void changed.push(f) };
}

const modeSelect = (): HTMLSelectElement => {
  const s = el("select", "y-git-remote");
  s.setAttribute("aria-label", "How the repository is committed");
  for (const [v, l] of [
    ["shared", "Shared: you commit and push yourself"],
    ["backup", "Backup: committed and pushed automatically when idle"],
  ]) {
    const o = document.createElement("option");
    o.value = v!;
    o.textContent = l!;
    s.append(o);
  }
  return s;
};

/** What the first step shows: the typed values (kept when a later step fails) and the last error. */
interface SourceForm {
  url: string;
  dest: string;
  token: string;
  overleaf: boolean;
  /** Overleaf: the project name the folder is named after ("" = the project id). */
  name: string;
  error: string | null;
}

/** What the first step asks for. `everything`: skip the folder step. */
type SourceAnswer = Omit<SourceForm, "error"> & { everything: boolean };

/** Step 1 of "Git: Add Repository": the address, the token and the folder. Resolves null when cancelled. */
function askSource(prefill: SourceForm): Promise<SourceAnswer | null> {
  return new Promise((resolve) => {
    const body = el("div", "y-repo-form");
    const kind = el("select", "y-git-remote");
    kind.setAttribute("aria-label", "Kind of repository");
    for (const [v, l] of [
      ["git", "Git repository"],
      ["overleaf", "Overleaf project"],
    ]) {
      const o = document.createElement("option");
      o.value = v!;
      o.textContent = l!;
      kind.append(o);
    }
    kind.value = prefill.overleaf ? "overleaf" : "git";
    const url = textInput("Repository address", prefill.url);
    url.placeholder = "https://github.com/me/data.git  or  git@github.com:me/data.git";
    const token = textInput("Access token", prefill.token, "password");
    const dest = textInput("Folder in the notes folder", prefill.dest);
    const name = textInput("Project name", prefill.name);
    name.placeholder = "e.g. Thesis 2026";
    const nameField = field("Name", name, " ");
    let destEdited = prefill.dest !== "";
    const tokenField = field("Access token", token, "Optional, for https addresses. ssh uses the keys loaded in your ssh agent (ssh-add).");
    const destField = field("Goes into the folder", dest, "Relative to the notes folder. It must not exist yet.");
    const err = el("div", "y-git-error");
    err.setAttribute("role", "alert");
    showError(err, prefill.error);
    const sync = (): void => {
      const ol = kind.value === "overleaf";
      tokenField.querySelector(".y-git-note")!.textContent = ol ? "The Overleaf git authentication token (Account settings). Required." : "Optional, for https addresses. ssh uses the keys loaded in your ssh agent (ssh-add).";
      url.placeholder = ol ? "https://git.overleaf.com/<project id>" : "https://github.com/me/data.git  or  git@github.com:me/data.git";
      choose.textContent = ol ? "Add project" : "Choose folders…";
      everything.hidden = ol;
      if (!destEdited && !ol) dest.value = url.value.trim() ? `repos/${slugFromUrl(url.value)}` : "";
      destField.hidden = ol;
      nameField.hidden = !ol;
    };
    // The core names the folder (`overleaf/<slug>`); the latest answer wins. A
    // name counts as valid only once the core has accepted it.
    let asked = 0;
    let nameOk = true;
    const showFolder = async (): Promise<void> => {
      const n = ++asked;
      const typed = name.value;
      let folder: string | null = null;
      let failed = false;
      nameOk = !typed.trim();
      if (typed.trim()) {
        try {
          const r = await dispatch({ type: "overleafFolder", data: { name: typed } });
          if (r.type === "overleafFolder") folder = r.data.folder;
        } catch {
          failed = true;
        }
      }
      if (n !== asked) return;
      nameOk = !typed.trim() || folder !== null;
      nameField.querySelector(".y-git-note")!.textContent = failed
        ? "The name could not be checked."
        : folder
          ? `Goes into ${folder}.`
          : typed.trim()
            ? "The name needs a letter or digit."
            : "Goes into overleaf/<project id> unless you name it.";
    };
    name.addEventListener("input", () => void showFolder());
    name.addEventListener("input", sync);
    url.addEventListener("input", sync);
    dest.addEventListener("input", () => {
      destEdited = true;
    });
    kind.addEventListener("change", sync);
    body.append(field("Kind", kind), field("Repository address", url), tokenField, destField, nameField, err);
    let everything!: HTMLButtonElement;
    let choose!: HTMLButtonElement;
    const finish = async (close: () => void, everythingWanted: boolean): Promise<void> => {
      const u = url.value.trim();
      if (!u) return showError(err, "Enter the address of the repository."), url.focus();
      const overleaf = kind.value === "overleaf";
      if (overleaf && !token.value) return showError(err, "Overleaf needs its access token."), token.focus();
      if (overleaf) {
        // Checked again here: an answer may still be on its way, or have failed.
        await showFolder();
        if (!nameOk) return showError(err, "The name needs a letter or digit (or could not be checked)."), name.focus();
      }
      if (!overleaf && !dest.value.trim()) return showError(err, "Say which folder the repository goes into."), dest.focus();
      close();
      resolve({ url: u, dest: dest.value.trim(), token: token.value, overleaf, name: name.value.trim(), everything: everythingWanted });
    };
    showModal({
      wide: true,
      title: "Add a git repository",
      body,
      actions: [
        { label: "Cancel", run: (c) => (c(), resolve(null)) },
        { label: "Clone everything", run: (c) => void finish(c, true) },
        { label: "Choose folders…", primary: true, run: (c) => void finish(c, false) },
      ],
    });
    // The buttons that the Overleaf variant relabels or hides.
    const buttons = body.closest(".y-modal")!.querySelectorAll<HTMLButtonElement>(".y-modal-actions button");
    everything = buttons[1]!;
    choose = buttons[2]!;
    sync();
    void showFolder();
    url.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        choose.click();
      }
    });
    url.focus();
  });
}

/** Step 2: which folders and how the repository is committed. Resolves null when cancelled; "back" asks for step 1 again. */
function askFolders(url: string, dest: string, all: string[], warning: string | null): Promise<Choice | "back" | null> {
  return new Promise((resolve) => {
    const body = el("div", "y-repo-form");
    body.append(el("p", "", `Choose the folders of ${url} that go into ${dest}. Only these are downloaded.`));
    const picker = folderPicker(all, null);
    const mode = modeSelect();
    const metadata = metadataSelect(true);
    body.append(picker.node, field("Commit mode", mode), field("YANTT metadata", metadata, "How much the app writes into notes: frontmatter, task ids, task fields."));
    if (warning) body.append(el("div", "y-git-note", warning));
    let primary!: HTMLButtonElement;
    const label = (): void => {
      if (!primary) return;
      const n = picker.value().length;
      primary.textContent = n === 0 ? "Clone everything" : `Clone ${n} folder${n === 1 ? "" : "s"}`;
    };
    picker.onChange(label);
    showModal({
      wide: true,
      title: "Choose folders",
      body,
      actions: [
        { label: "Cancel", run: (c) => (c(), resolve(null)) },
        { label: "Back", run: (c) => (c(), resolve("back")) },
        { label: "Clone", primary: true, run: (c) => (c(), resolve({ folders: picker.value(), mode: mode.value as GitMode, metadata: metadata.value === "" ? null : (metadata.value as GitMetadata) })) },
      ],
    });
    primary = body.closest(".y-modal")!.querySelectorAll<HTMLButtonElement>(".y-modal-actions button")[2]!;
    label();
  });
}

/**
 * "Git: Add Repository": address, optional token and destination, then the folders to check out.
 * Nothing appears in the notes folder until the user confirms the folders; closing the dialog drops the download.
 */
export async function addRepositoryFlow(): Promise<void> {
  let form: SourceForm = { url: "", dest: "", token: "", overleaf: false, name: "", error: null };
  for (;;) {
    const src = await askSource(form);
    if (!src) return;
    form = { url: src.url, dest: src.dest, token: src.token, overleaf: src.overleaf, name: src.name, error: null };
    if (src.overleaf) {
      const e = await overleafAdd(src.url, src.name, src.token);
      if (e === null) return;
      form.error = e;
      continue;
    }
    // Step 1: download the structure (no file contents).
    let jobId: number | null = null;
    const closeProgress = showProgress("Cloning", `Contacting ${src.url} …`, () => cancelJob(jobId));
    let result: JobResult | null = null;
    let failure: string | null = null;
    try {
      result = await runJob(
        () => dispatch({ type: "repoPrepare", data: { url: src.url, dest: src.dest, token: src.token === "" ? null : src.token } }),
        (id) => (jobId = id),
      );
    } catch (e) {
      failure = errorText(e);
    }
    closeProgress();
    if (result && result.job.state === "cancelled") continue;
    if (result && result.job.state === "failed") failure = result.job.detail ?? "The clone failed.";
    if (failure !== null || !result?.prepared) {
      form.error = failure ?? "The clone failed.";
      continue;
    }
    const prepared = result.prepared;
    if (prepared.warning) toast(prepared.warning);
    let folders: string[] = [];
    let mode: GitMode = "shared";
    let metadata: GitMetadata | null = null;
    if (!src.everything) {
      const c = await askFolders(src.url, src.dest, prepared.folders, prepared.warning);
      if (c === null) {
        await dispatch({ type: "repoDiscard", data: { prepare: prepared.prepare } }).catch(() => {});
        return;
      }
      if (c === "back") {
        await dispatch({ type: "repoDiscard", data: { prepare: prepared.prepare } }).catch(() => {});
        continue;
      }
      ({ folders, mode, metadata } = c);
    }
    // Step 2: download the files of the chosen folders and place the clone.
    let id2: number | null = null;
    const close2 = showProgress("Adding repository", folders.length ? `Downloading ${folders.join(", ")} …` : "Downloading the repository …", () => cancelJob(id2));
    let end: JobResult | null = null;
    let fail2: string | null = null;
    try {
      end = await runJob(
        () => dispatch({ type: "repoFinish", data: { prepare: prepared.prepare, mode, folders, metadata } }),
        (id) => (id2 = id),
      );
    } catch (e) {
      fail2 = errorText(e);
    }
    close2();
    if (end && end.job.state === "cancelled") {
      toast("Adding the repository was cancelled");
      return;
    }
    if (end && end.job.state === "failed") fail2 = end.job.detail ?? "Adding the repository failed.";
    if (fail2 !== null || !end?.added) {
      toastError(`Repository not added: ${splitError(fail2 ?? "unknown error").sentence}`);
      // The prepared clone is used up by a failed finish: start again.
      form.error = fail2;
      continue;
    }
    await gitStore().refresh();
    toast(folders.length ? `Added ${end.added} (${folders.join(", ")})` : `Added ${end.added}`);
    return;
  }
}

/** Adds an Overleaf project. Returns an error text, or null when it worked. */
async function overleafAdd(url: string, name: string, token: string): Promise<string | null> {
  const closeProgress = showProgress("Adding Overleaf project", `Cloning ${url} …`, () => {});
  try {
    const r = await dispatch({ type: "overleafAdd", data: { url, name, token } });
    if (r.type === "gitStatus") gitStore().set(r.data.repos);
    toast("Added the Overleaf project");
    return null;
  } catch (e) {
    return errorText(e);
  } finally {
    closeProgress();
  }
}

/**
 * "Git: Edit Folder Selection": the folders of repository `root` with the checked-out ones ticked. Folders with
 * local files cannot be dropped; the core says which files hold them back.
 */
export async function editFoldersFlow(root: string): Promise<void> {
  let info: { folders: string[]; selected: string[] | null };
  try {
    const r = await dispatch({ type: "repoFolders", data: { root } });
    if (r.type !== "repoFolders") throw new Error(`unexpected reply: ${r.type}`);
    info = r.data;
  } catch (e) {
    toastError(`Cannot read the folders of ${root}: ${splitError(errorText(e)).sentence}`);
    return;
  }
  let error: string | null = null;
  for (;;) {
    const folders = await new Promise<string[] | null>((resolve) => {
      const body = el("div", "y-repo-form");
      body.append(el("p", "", `Folders of ${root} that are checked out. Unticked folders are removed from disk and can be added again later.`));
      const picker = folderPicker(info.folders, info.selected);
      const err = el("div", "y-git-error");
      err.setAttribute("role", "alert");
      showError(err, error);
      body.append(picker.node, err);
      showModal({
      wide: true,
        title: "Edit folder selection",
        body,
        actions: [
          { label: "Cancel", run: (c) => (c(), resolve(null)) },
          { label: "Apply", primary: true, run: (c) => (c(), resolve(picker.value())) },
        ],
      });
    });
    if (folders === null) return;
    let id: number | null = null;
    const close = showProgress("Changing folders", "Updating the checked-out folders …", () => cancelJob(id));
    let end: JobResult | null = null;
    let failure: string | null = null;
    try {
      end = await runJob(
        () => dispatch({ type: "repoSetFolders", data: { root, folders } }),
        (i) => (id = i),
      );
    } catch (e) {
      failure = errorText(e);
    }
    close();
    if (end && end.job.state === "cancelled") return;
    if (end && end.job.state === "failed") failure = end.job.detail ?? "The change failed.";
    if (failure === null) {
      await gitStore().refresh();
      toast(folders.length ? `${root} now checks out ${folders.join(", ")}` : `${root} now checks out everything`);
      return;
    }
    error = failure;
    info = { ...info, selected: folders.length ? folders : null };
  }
}

/** What the Edit Repository dialog answers. */
interface EditAnswer {
  /** The folder in the notes folder (moved if it differs). */
  folder: string;
  mode: GitMode;
  metadata: GitMetadata;
  /** Open the folder selection next. */
  folders: boolean;
}

function askEdit(r: GitRepoState, error: string | null): Promise<EditAnswer | null> {
  return new Promise((resolve) => {
    const body = el("div", "y-repo-form");
    const what = r.kind === "overleaf" ? "Overleaf project" : r.folders ? `checks out ${r.folders.join(", ")}` : "checks out everything";
    body.append(el("p", "", `${r.root} (${what})`));
    const mode = modeSelect();
    mode.value = r.mode;
    // An Overleaf project is pushed by hand only.
    mode.disabled = r.kind === "overleaf";
    const metadata = metadataSelect(false);
    metadata.value = r.metadata;
    const folder = textInput("Folder in the notes folder", r.root);
    const err = el("div", "y-git-error");
    err.setAttribute("role", "alert");
    showError(err, error);
    body.append(field("Folder", folder, "Relative to the notes folder. A new folder moves the repository there; it must not exist yet."), field("Commit mode", mode), field("YANTT metadata", metadata, "Existing metadata stays; use Strip YANTT Metadata to remove it."), err);
    const answer = (close: () => void, folders: boolean): void => {
      close();
      resolve({ folder: folder.value.trim().replace(/^\/+|\/+$/g, ""), mode: mode.value as GitMode, metadata: metadata.value as GitMetadata, folders });
    };
    const actions = [{ label: "Cancel", run: (c: () => void) => (c(), resolve(null)) }];
    if (r.kind === "plain") actions.push({ label: "Folders…", run: (c: () => void) => answer(c, true) });
    showModal({ wide: true, title: "Edit repository", body, actions: [...actions, { label: "Apply", primary: true, run: (c) => answer(c, false) }] });
  });
}

function confirmBackup(r: GitRepoState): Promise<boolean> {
  return new Promise((resolve) => {
    const n = r.files.length;
    const body = el("div", "y-repo-form");
    body.append(
      el("p", "", `In backup mode ${r.root} is committed and pushed automatically after idle time.`),
      el("p", "", n === 0 ? "It has no uncommitted changes." : `Its ${n} uncommitted change${n === 1 ? "" : "s"} will be committed and pushed with the next backup.`),
    );
    showModal({
      title: "Switch to backup?",
      body,
      actions: [
        { label: "Cancel", run: (c) => (c(), resolve(false)) },
        { label: "Switch to backup", primary: true, run: (c) => (c(), resolve(true)) },
      ],
    });
  });
}

/**
 * "Git: Edit Repository…": commit mode and metadata level of a nested repository, and (plain ones) its folder
 * selection. The core writes `.notes.toml` only if it still says what the dialog showed.
 */
export async function editRepositoryFlow(start: string): Promise<void> {
  let root = start;
  let error: string | null = null;
  for (;;) {
    const r = gitStore().repos().find((x) => x.root === root);
    if (!r || root === "") return void toastError(`${root || "The notes folder"} is not a nested repository`);
    const a = await askEdit(r, error);
    if (!a) return;
    if (a.folder !== "" && a.folder !== root) {
      try {
        const res = await dispatch({ type: "repoMove", data: { root, to: a.folder } });
        if (res.type === "gitStatus") gitStore().set(res.data.repos);
      } catch (e) {
        error = errorText(e);
        await gitStore().refresh().catch(() => {});
        continue;
      }
      toast(`Moved ${root} to ${a.folder}`);
      root = a.folder;
    }
    const changed = a.mode !== r.mode || a.metadata !== r.metadata;
    if (changed) {
      if (r.mode === "shared" && a.mode === "backup" && !(await confirmBackup(r))) continue;
      try {
        const res = await dispatch({ type: "repoEdit", data: { root, expectMode: r.mode, expectMetadata: r.metadata, mode: a.mode, metadata: a.metadata } });
        if (res.type === "gitStatus") gitStore().set(res.data.repos);
      } catch (e) {
        error = errorText(e);
        await gitStore().refresh().catch(() => {});
        continue;
      }
      toast(`${root}: ${a.mode}, metadata ${a.metadata}`);
    }
    if (a.folders) await editFoldersFlow(root);
    return;
  }
}
