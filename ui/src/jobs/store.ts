import type { CoreEvent, JobInfo } from "../gen";
import { onCoreEvent } from "../ipc";

/** Background jobs the core reports (`job` events): queued, running and recently finished. */
export class JobsStore {
  private readonly byId = new Map<number, JobInfo>();
  private readonly subs = new Set<() => void>();
  private off: (() => void) | null = null;

  /** Starts listening to core events (once). */
  start(): void {
    this.off ??= onCoreEvent((e: CoreEvent) => {
      if (e.type === "job") this.apply(e.data.job);
    });
  }

  stop(): void {
    this.off?.();
    this.off = null;
  }

  apply(job: JobInfo): void {
    this.byId.set(job.id, job);
    // Only the latest finished jobs are kept.
    const done = [...this.byId.values()].filter((j) => j.state !== "queued" && j.state !== "running");
    for (const j of done.slice(0, Math.max(0, done.length - 20))) this.byId.delete(j.id);
    for (const f of [...this.subs]) f();
  }

  /** Replaces the known jobs with a list from the core. */
  load(jobs: JobInfo[]): void {
    this.byId.clear();
    for (const j of jobs) this.byId.set(j.id, j);
    for (const f of [...this.subs]) f();
  }

  /** Queued and running jobs, oldest first. */
  active(): JobInfo[] {
    return this.all().filter((j) => j.state === "queued" || j.state === "running");
  }

  /** All known jobs: active ones first, then the finished, newest first. */
  all(): JobInfo[] {
    const v = [...this.byId.values()].sort((a, b) => a.id - b.id);
    const act = v.filter((j) => j.state === "queued" || j.state === "running");
    return [...act, ...v.filter((j) => !act.includes(j)).reverse()];
  }

  subscribe(f: () => void): () => void {
    this.subs.add(f);
    return () => this.subs.delete(f);
  }
}

let store: JobsStore | null = null;

export function jobsStore(): JobsStore {
  return (store ??= new JobsStore());
}

/** Test hook. */
export function setJobsStore(s: JobsStore | null): void {
  store = s;
}
