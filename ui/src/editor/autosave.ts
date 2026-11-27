import type { UiError } from "../gen";
export type SaveResult = { kind: "saved"; version: number; hash: string } | { kind: "conflict"; disk: string };

export interface SaveTransport {
  save(id: number, version: number, text: string): Promise<SaveResult>;
}

export type SaveStatus = "clean" | "dirty" | "saving" | "conflict" | "error";

export interface AutoSaverOptions {
  idleMs?: number;
  onStatus?: (s: SaveStatus) => void;
  onConflict?: () => void;
  onError?: (e: unknown) => void;
  setTimer?: typeof setTimeout;
  clearTimer?: typeof clearTimeout;
}

function isStaleVersion(e: unknown): boolean {
  return typeof e === "object" && e !== null && (e as Partial<UiError>).kind === "staleVersion";
}

/** Debounced, coalescing autosave with at most one save in flight. */
export class AutoSaver {
  private version = 0;
  private savedVersion = 0;
  private inflight: Promise<void> | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private state: SaveStatus = "clean";
  private disposed = false;
  private halted = false;
  private readonly idleMs: number;
  private readonly setTimer: typeof setTimeout;
  private readonly clearTimer: typeof clearTimeout;

  constructor(
    private readonly id: number,
    private readonly transport: SaveTransport,
    private readonly getText: () => string,
    private readonly opts: AutoSaverOptions = {},
  ) {
    this.idleMs = opts.idleMs ?? 1000;
    this.setTimer = opts.setTimer ?? ((...a: Parameters<typeof setTimeout>) => setTimeout(...a));
    this.clearTimer = opts.clearTimer ?? ((t) => clearTimeout(t));
  }

  get status(): SaveStatus {
    return this.state;
  }

  edited(): void {
    this.version += 1;
    if (this.disposed || this.halted || this.state === "conflict") return;
    if (this.state !== "saving") this.setStatus("dirty");
    this.schedule();
  }

  async flush(): Promise<void> {
    this.cancelTimer();
    for (;;) {
      if (this.inflight) {
        await this.inflight;
        continue;
      }
      if (!this.needsSave()) return;
      await this.doSave();
      if (this.state === "error") return;
    }
  }

  dispose(): void {
    this.disposed = true;
    this.cancelTimer();
  }

  private needsSave(): boolean {
    return this.state !== "conflict" && !this.halted && this.version > this.savedVersion;
  }

  private setStatus(s: SaveStatus): void {
    if (this.state === s) return;
    this.state = s;
    this.opts.onStatus?.(s);
  }

  private cancelTimer(): void {
    if (this.timer !== undefined) this.clearTimer(this.timer);
    this.timer = undefined;
  }

  private schedule(): void {
    this.cancelTimer();
    this.timer = this.setTimer(() => {
      this.timer = undefined;
      if (!this.inflight) void this.doSave();
    }, this.idleMs);
  }

  private doSave(): Promise<void> {
    this.cancelTimer();
    const p = this.run().finally(() => {
      this.inflight = null;
    });
    this.inflight = p;
    return p;
  }

  private async run(): Promise<void> {
    const sent = this.version;
    this.setStatus("saving");
    try {
      const r = await this.transport.save(this.id, sent, this.getText());
      if (r.kind === "conflict") {
        this.setStatus("conflict");
        this.opts.onConflict?.();
        return;
      }
      this.savedVersion = Math.max(this.savedVersion, sent);
      if (this.version === sent) {
        this.setStatus("clean");
      } else {
        this.setStatus("dirty");
        if (!this.disposed) this.schedule();
      }
    } catch (e) {
      if (isStaleVersion(e)) {
        // Retrying cannot succeed; stop like on a conflict.
        this.halted = true;
      } else {
        // Bump so that a retry sends a strictly greater version.
        this.version += 1;
      }
      this.setStatus("error");
      this.opts.onError?.(e);
    }
  }
}
