import "../styles/jobs.css";
import type { JobInfo } from "../gen";
import { dispatch } from "../ipc";
import { jobsStore } from "../jobs/store";
import { commands, statusItems } from "../registry";
import { refreshStatusBar } from "../shell/statusbar";
import { openQuickInput, type Item } from "../shell/quickinput";
import { toastError } from "../shell/toast";

const STATE_LABEL: Record<JobInfo["state"], string> = {
  queued: "waiting",
  running: "running",
  done: "done",
  failed: "failed",
  cancelled: "cancelled",
};

/** Rows of the Jobs list: unfinished jobs can be cancelled by picking them. */
export function jobItems(jobs: JobInfo[]): Item[] {
  if (jobs.length === 0) return [{ id: "none", label: "No jobs", disabled: true }];
  return jobs.map((j) => {
    const live = j.state === "queued" || j.state === "running";
    return {
      id: String(j.id),
      label: live ? `Cancel: ${j.title}` : j.title,
      detail: `${j.kind} · ${STATE_LABEL[j.state]}${j.detail ? ` · ${j.detail}` : ""}`,
      disabled: !live,
      data: j.id,
    };
  });
}

export async function cancelJob(id: number): Promise<void> {
  try {
    await dispatch({ type: "jobCancel", data: { id } });
  } catch (e) {
    toastError(`The job could not be cancelled: ${(e as { message?: string } | null)?.message ?? String(e)}`);
  }
}

/** "Jobs: Show…": the list of jobs; picking an unfinished one cancels it. */
export function showJobs(): void {
  void dispatch({ type: "jobList" })
    .then((r) => {
      if (r.type === "jobs") jobsStore().load(r.data.jobs);
    })
    .catch(() => undefined);
  openQuickInput({
    placeholder: "Jobs (pick one to cancel it)",
    items: () => jobItems(jobsStore().all()),
    onPick: (item) => {
      if (typeof item.data === "number") void cancelJob(item.data);
    },
  });
}

/** The spinner item of the status pill ("2 jobs"); a click opens the Jobs list. */
export function registerJobCommands(): void {
  if (!statusItems.has("jobs")) {
    statusItems.register("jobs", {
      id: "jobs",
      side: "left",
      priority: 15,
      render(el) {
        const n = jobsStore().active().length;
        el.hidden = n === 0;
        el.replaceChildren();
        if (n === 0) return;
        const spin = document.createElement("span");
        spin.className = "y-job-spinner";
        spin.setAttribute("aria-hidden", "true");
        el.append(spin, `${n} job${n === 1 ? "" : "s"}`);
        el.title = `${jobsStore().active().map((j) => j.title).join("\n")}\nClick to show the jobs`;
      },
      onClick: showJobs,
    });
    jobsStore().subscribe(refreshStatusBar);
  }
  jobsStore().start();
  if (!commands.has("jobs.show")) commands.register("jobs.show", { id: "jobs.show", title: "Jobs: Show…", run: showJobs });
}
