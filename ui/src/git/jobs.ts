import type { CoreEvent, JobInfo, Reply } from "../gen";
import { dispatch, onCoreEvent } from "../ipc";
import { showModal } from "../shell/overlay";

/** What a finished job left: its last state and the result events that named it. */
export interface JobResult {
  job: JobInfo;
  prepared: { prepare: string; folders: string[]; warning: string | null } | null;
  added: string | null;
}

const FINAL = new Set(["done", "failed", "cancelled"]);

/**
 * Starts a core job with `start` and waits for its end. The result events (`repoPrepared`, `repoAdded`)
 * can arrive before the reply that names the job, so every event is kept and looked at by job id.
 */
export async function runJob(start: () => Promise<Reply>, onId: (id: number) => void = () => {}): Promise<JobResult> {
  const events: CoreEvent[] = [];
  let wake = (): void => {};
  const off = onCoreEvent((e) => {
    events.push(e);
    wake();
  });
  try {
    const r = await start();
    if (r.type !== "jobStarted") throw new Error(`unexpected reply: ${r.type}`);
    const id = r.data.id;
    onId(id);
    for (;;) {
      const end = events.find((e) => e.type === "job" && e.data.job.id === id && FINAL.has(e.data.job.state));
      if (end && end.type === "job") {
        let prepared: JobResult["prepared"] = null;
        let added: string | null = null;
        for (const e of events) {
          if (e.type === "repoPrepared" && e.data.job === id) prepared = { prepare: e.data.prepare, folders: e.data.folders, warning: e.data.warning };
          if (e.type === "repoAdded" && e.data.job === id) added = e.data.path;
        }
        return { job: end.data.job, prepared, added };
      }
      await new Promise<void>((resolve) => {
        wake = resolve;
      });
    }
  } finally {
    off();
  }
}

export const cancelJob = (id: number | null): void => {
  if (id !== null) void dispatch({ type: "jobCancel", data: { id } }).catch(() => {});
};

/** A modal that shows a running job with a Cancel button. Returns a function that closes it. */
export function showProgress(title: string, text: string, onCancel: () => void): () => void {
  const body = document.createElement("div");
  body.className = "y-repo-progress";
  const msg = document.createElement("p");
  msg.textContent = text;
  msg.setAttribute("role", "status");
  const note = document.createElement("p");
  note.className = "y-git-note";
  note.textContent = "Large repositories take a while. You can cancel at any time.";
  body.append(msg, note);
  return showModal({
    title,
    body,
    actions: [{ label: "Cancel", run: (close) => (close(), onCancel()) }],
  });
}
