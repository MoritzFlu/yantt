import type { UiError } from "../gen";
import type { ChangeOrigin } from "../gen/ChangeOrigin";
export type SaveResult =
  | { kind: "saved"; version: number; hash: string }
  | { kind: "conflict"; disk: string; diskText: string | null; origin?: ChangeOrigin }
  | { kind: "missing" }
  /** A git operation is running: the core kept the text and replays the save afterwards (`saveReplayed`). */
  | { kind: "queued"; version: number };

export interface SaveTransport {
  /** `base` is the hash of the disk content the text derives from. */
  save(id: number, version: number, base: string, force: boolean, text: string): Promise<SaveResult>;
  /** Writes the journal of an unsaved document; `version` is the editor version of `text`. */
  journal?(id: number, base: string, text: string, version: number): Promise<void>;
  /** Deletes the journal of a note. */
  discardRecovery?(path: string): Promise<void>;
}

/** What the disk held when a save was refused. */
export type ConflictInfo = { kind: "conflict"; disk: string; diskText: string | null; origin?: ChangeOrigin } | { kind: "missing" };

export type SaveStatus = "clean" | "dirty" | "saving" | "queued" | "conflict" | "error";

/** What became of a queued save (`ReplayOutcome` of the core). */
export type ReplayResult = "saved" | "conflict" | "missing" | "failed";

export interface AutoSaverOptions {
  /** Hash of the disk content the editor text was loaded from (`Opened.hash`). */
  base?: string;
  idleMs?: number;
  onStatus?: (s: SaveStatus) => void;
  onConflict?: () => void;
  /** A save of `text` succeeded: the disk now holds it (`hash`). */
  onSaved?: (text: string, hash: string) => void;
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
  private paused = false;
  private base: string;
  /** Set when the last save was refused because the disk changed or the file is gone. */
  lastConflict: ConflictInfo | null = null;
  private readonly idleMs: number;
  private readonly setTimer: typeof setTimeout;
  private readonly clearTimer: typeof clearTimeout;

  constructor(
    private readonly id: number,
    private readonly transport: SaveTransport,
    private readonly getText: () => string,
    private readonly opts: AutoSaverOptions = {},
  ) {
    this.base = opts.base ?? "";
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
    if (this.state !== "saving" && this.state !== "queued") this.setStatus("dirty");
    // While a save is queued the core replays it; saving again would race the replay.
    if (!this.paused && this.state !== "queued") this.schedule();
  }

  /** Hash the next save is based on. */
  get currentBase(): string {
    return this.base;
  }

  /** Editor version: grows with every edit (the same counter `save` sends). */
  get currentVersion(): number {
    return this.version;
  }

  /** True while there are edits not yet saved (or a save is in flight). */
  get dirty(): boolean {
    return this.version > this.savedVersion || this.inflight !== null;
  }

  /** Stops automatic saves (and `flush`) until `resume`; edits keep the document dirty. */
  pause(): void {
    this.paused = true;
    this.cancelTimer();
  }

  /** Leaves the paused or conflict state; saves pending edits after the idle delay. */
  resume(): void {
    this.paused = false;
    if (this.disposed) return;
    if (this.state === "conflict") this.setStatus(this.version > this.savedVersion ? "dirty" : "clean");
    if (this.version > this.savedVersion && !this.halted) this.schedule();
  }

  /** Replaces the hash the next save is based on. */
  setBase(base: string): void {
    this.base = base;
  }

  /** Declares the current editor text identical to the disk (`base`): nothing left to save. */
  markSynced(base: string): void {
    this.base = base;
    this.savedVersion = this.version;
    this.lastConflict = null;
    if (this.state === "dirty" || this.state === "conflict" || this.state === "queued") this.setStatus("clean");
  }

  /**
   * The core replayed the save queued for `version` after a git operation. `saved` adopts the new
   * hash; every other outcome retries as a normal save, which reports the real conflict or error.
   */
  async replayed(version: number, outcome: ReplayResult, hash: string | null): Promise<void> {
    // The event can overtake the reply of the save it belongs to.
    while (this.inflight) await this.inflight;
    if (this.disposed || this.state !== "queued") return;
    if (outcome === "saved" && hash !== null) {
      this.base = hash;
      this.savedVersion = Math.max(this.savedVersion, version);
      if (this.version === this.savedVersion) this.setStatus("clean");
      else {
        this.setStatus("dirty");
        if (!this.paused && !this.halted) this.schedule();
      }
      return;
    }
    this.setStatus("dirty");
    if (!this.paused && !this.halted) this.schedule();
  }

  /** Saves now with `force`, ignoring pause and conflict state (the user decided). */
  async saveForced(): Promise<void> {
    this.cancelTimer();
    while (this.inflight) await this.inflight;
    this.lastConflict = null;
    // A forced save of unchanged text (Save again after a delete) still needs a version newer than the last one saved.
    if (this.version <= this.savedVersion) this.version += 1;
    await this.doSave(true);
  }

  async flush(): Promise<void> {
    this.cancelTimer();
    for (;;) {
      if (this.inflight) {
        await this.inflight;
        continue;
      }
      if (!this.needsSave()) return;
      await this.doSave(false);
      if (this.state === "error") return;
    }
  }

  dispose(): void {
    this.disposed = true;
    this.cancelTimer();
  }

  private needsSave(): boolean {
    return this.state !== "conflict" && this.state !== "queued" && !this.halted && !this.paused && this.version > this.savedVersion;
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
    if (this.paused || this.state === "queued") return;
    this.timer = this.setTimer(() => {
      this.timer = undefined;
      if (!this.inflight && !this.paused) void this.doSave(false);
    }, this.idleMs);
  }

  private doSave(force: boolean): Promise<void> {
    this.cancelTimer();
    const p = this.run(force).finally(() => {
      this.inflight = null;
    });
    this.inflight = p;
    return p;
  }

  private async run(force: boolean): Promise<void> {
    const sent = this.version;
    this.setStatus("saving");
    try {
      const text = this.getText();
      const r = await this.transport.save(this.id, sent, this.base, force, text);
      if (r.kind === "conflict" || r.kind === "missing") {
        this.lastConflict = r.kind === "missing" ? r : { kind: "conflict", disk: r.disk, diskText: r.diskText, ...(r.origin ? { origin: r.origin } : {}) };
        this.setStatus("conflict");
        this.opts.onConflict?.();
        return;
      }
      if (r.kind === "queued") {
        this.setStatus("queued");
        return;
      }
      this.base = r.hash;
      this.savedVersion = Math.max(this.savedVersion, sent);
      this.opts.onSaved?.(text, r.hash);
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
