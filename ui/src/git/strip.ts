import type { GitRepoState, StripFile, StripKinds } from "../gen";
import { dispatch } from "../ipc";
import { showModal } from "../shell/overlay";
import { toast, toastError } from "../shell/toast";
import { errorText } from "../util/error";
import "../styles/git.css";

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

const KINDS: [keyof StripKinds, string, boolean][] = [
  ["frontmatter", "Frontmatter keys the app writes (created, type, topics)", true],
  ["ids", "Task ids (^t-…)", true],
  ["fields", "Task fields (status, scheduled, due, done): their dates are lost", false],
];

function askKinds(repo: GitRepoState): Promise<StripKinds | null> {
  return new Promise((resolve) => {
    const body = el("div", "y-repo-form");
    body.append(el("p", "", `Removes what YANTT writes into the notes of ${repo.root}. Other frontmatter and text stay as they are. You see every change before anything is written.`));
    const box = el("div", "y-strip-kinds");
    const inputs = new Map<keyof StripKinds, HTMLInputElement>();
    for (const [k, label, on] of KINDS) {
      const row = el("label", "y-repo-row");
      const i = el("input", "");
      i.type = "checkbox";
      i.checked = on;
      i.dataset.kind = k;
      inputs.set(k, i);
      row.append(i, el("span", "", label));
      box.append(row);
    }
    body.append(box);
    showModal({
      wide: true,
      title: "Strip YANTT metadata",
      body,
      actions: [
        { label: "Cancel", run: (c) => (c(), resolve(null)) },
        {
          label: "Preview",
          primary: true,
          run: (c) => {
            const kinds = { frontmatter: inputs.get("frontmatter")!.checked, ids: inputs.get("ids")!.checked, fields: inputs.get("fields")!.checked };
            c();
            resolve(kinds.frontmatter || kinds.ids || kinds.fields ? kinds : null);
          },
        },
      ],
    });
  });
}

function showPreview(files: StripFile[], skipped: string[], kept: string[]): Promise<boolean> {
  return new Promise((resolve) => {
    const body = el("div", "y-repo-form");
    const n = files.length;
    body.append(el("p", "", `${n} note${n === 1 ? "" : "s"} would change. A note changed after this preview is skipped.`));
    const pre = el("div", "y-strip-preview");
    pre.setAttribute("aria-label", "Changes");
    for (const f of files) {
      pre.append(el("div", "y-strip-file", f.path));
      for (const l of f.lines) {
        const d = el("div", "y-strip-line", `${l.del ? "-" : "+"} ${l.line}: ${l.text}`);
        d.dataset.del = String(l.del);
        pre.append(d);
      }
    }
    body.append(pre);
    if (skipped.length) body.append(el("div", "y-git-note", `Not stripped: ${skipped.join("; ")}`));
    for (const k of kept) body.append(el("div", "y-git-note", k));
    showModal({
      wide: true,
      title: "Strip YANTT metadata: preview",
      body,
      actions: [
        { label: "Cancel", run: (c) => (c(), resolve(false)) },
        { label: n === 0 ? "Nothing to strip" : `Strip ${n} note${n === 1 ? "" : "s"}`, primary: true, run: (c) => (c(), resolve(n > 0)) },
      ],
    });
  });
}

function confirmShared(repo: GitRepoState, n: number): Promise<boolean> {
  return new Promise((resolve) => {
    const body = el("div", "y-repo-form");
    body.append(el("p", "", `${repo.root} is shared with others. The ${n} changed note${n === 1 ? "" : "s"} show up in their history once you commit and push.`));
    showModal({
      title: "Strip in a shared repository?",
      body,
      actions: [
        { label: "Cancel", run: (c) => (c(), resolve(false)) },
        { label: "Strip anyway", primary: true, run: (c) => (c(), resolve(true)) },
      ],
    });
  });
}

/** "Strip YANTT Metadata…": choose what, preview every change, then write each note only if it is unchanged. */
export async function stripMetadataFlow(repo: GitRepoState): Promise<void> {
  const kinds = await askKinds(repo);
  if (!kinds) return;
  let files: StripFile[];
  let skipped: string[];
  let kept: string[];
  try {
    const r = await dispatch({ type: "stripPreview", data: { scope: repo.root, kinds } });
    if (r.type !== "stripPreview") throw new Error(`unexpected reply: ${r.type}`);
    ({ files, skipped, kept } = r.data);
  } catch (e) {
    return void toastError(`No preview: ${errorText(e)}`);
  }
  if (!(await showPreview(files, skipped, kept))) return;
  if (repo.mode === "shared" && !(await confirmShared(repo, files.length))) return;
  try {
    const r = await dispatch({ type: "stripApply", data: { files: files.map((f) => ({ path: f.path, expect: f.expect })), kinds } });
    if (r.type !== "stripApplied") throw new Error(`unexpected reply: ${r.type}`);
    const { written, skipped: left } = r.data;
    if (left.length) toastError(`Stripped ${written.length} note${written.length === 1 ? "" : "s"}; not stripped: ${left.join("; ")}`);
    else toast(`Stripped ${written.length} note${written.length === 1 ? "" : "s"}`);
  } catch (e) {
    toastError(`Not stripped: ${errorText(e)}`);
  }
}
