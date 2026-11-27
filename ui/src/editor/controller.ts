import { EditorView } from "@codemirror/view";
import { Transaction } from "@codemirror/state";
import { isolateHistory } from "@codemirror/commands";
import type { ContentHash, DocId, DocMeta } from "../gen";
import type { Recovery } from "../gen/Recovery";
import { AutoSaver, type ConflictInfo, type SaveStatus, type SaveTransport } from "./autosave";
import { Banner } from "./banner";
import { changedRegion, unifiedDiff } from "./diff";
import { createEditor } from "./editor-view";
import { addExternalMarks, addMarksEffects, clearExternalMarks, externalChange, type MarkRange } from "./marks";

export interface ControllerOptions {
  /** Element that becomes the panel content (banner above the editor). */
  root: HTMLElement;
  path: string;
  docId: DocId;
  base: ContentHash;
  text: string;
  meta: DocMeta;
  transport: SaveTransport;
  /** Journaled text found on open. */
  recovery?: Recovery | null;
  /** Text last seen by the user (marks changes made while the note was closed). */
  seenText?: string | null;
  /** Dock panel id (stays stable when the file moves). */
  panelId?: string;
  onStatus?: (s: SaveStatus) => void;
  onError?: (e: unknown) => void;
  onFocus?: (c: EditorController) => void;
  /** Called when the file moved; the panel title and parameters follow. */
  onMoved?: (c: EditorController) => void;
  /** Called by the "Close" action of the deleted-on-disk banner. */
  onCloseRequest?: (c: EditorController) => void;
}

const JOURNAL_MS = 2000;

/** "5 minutes ago" style text for a Unix-seconds timestamp. */
export function relativeTime(tsSecs: number, nowMs: number = Date.now()): string {
  const s = Math.max(0, Math.round(nowMs / 1000 - tsSecs));
  if (s < 60) return "moments ago";
  const unit = (n: number, w: string): string => `${n} ${w}${n === 1 ? "" : "s"} ago`;
  if (s < 3600) return unit(Math.floor(s / 60), "minute");
  if (s < 86400) return unit(Math.floor(s / 3600), "hour");
  return unit(Math.floor(s / 86400), "day");
}

type BannerState = "none" | "recovery" | "conflict" | "missing" | "binary";

/** Per-panel editor logic: view, autosave and the handling of changes made on disk. */
export class EditorController {
  path: string;
  readonly docId: DocId;
  readonly panelId: string;
  readonly view: EditorView;
  readonly saver: AutoSaver;
  readonly banner: Banner;
  readonly host: HTMLElement;
  private bannerState: BannerState = "none";
  /** Disk text (and hash) kept while a conflict banner is shown. */
  diskText: string | null = null;
  diskHash: ContentHash | null = null;
  private journalTimer: ReturnType<typeof setTimeout> | undefined;
  private disposed = false;

  constructor(private readonly o: ControllerOptions) {
    this.path = o.path;
    this.docId = o.docId;
    this.panelId = o.panelId ?? "editor:" + o.path;
    this.banner = new Banner(o.root);
    this.host = document.createElement("div");
    this.host.className = "y-editor-host";
    o.root.appendChild(this.host);
    this.saver = new AutoSaver(o.docId, o.transport, () => this.view.state.sliceDoc(), {
      base: o.base,
      onStatus: (s) => o.onStatus?.(s),
      onConflict: () => this.onSaveConflict(),
      onError: (e) => o.onError?.(e),
    });
    this.view = createEditor(this.host, o.text, o.meta, () => {
      this.saver.edited();
      this.scheduleJournal();
    });
    this.banner.setEscapeHandler(() => this.view.focus());
    this.view.dom.addEventListener("focusin", () => o.onFocus?.(this));
    this.view.dom.addEventListener("focusout", () => void this.saver.flush());
    if (o.recovery) this.showRecovery(o.recovery);
    else if (o.seenText != null) this.markSeenChanges(o.seenText);
  }

  // --- journal -----------------------------------------------------------

  private scheduleJournal(): void {
    if (this.disposed) return;
    clearTimeout(this.journalTimer);
    this.journalTimer = setTimeout(() => void this.journalNow(), JOURNAL_MS);
  }

  /** Writes the swap journal if the document is dirty (never while clean or while a recovery is pending). */
  async journalNow(): Promise<void> {
    clearTimeout(this.journalTimer);
    this.journalTimer = undefined;
    if (this.disposed || this.bannerState === "recovery" || !this.saver.dirty) return;
    try {
      await this.o.transport.journal?.(this.docId, this.base, this.view.state.sliceDoc());
    } catch (e) {
      console.warn("journal failed", e);
    }
  }

  // --- recovery and seen marks -------------------------------------------

  private markSeenChanges(seen: string): void {
    const state = this.view.state;
    const r = changedRegion(state.toText(seen).toJSON(), state.doc.toJSON());
    if (r.endB <= r.start) return; // nothing added or changed (pure deletion has no text to mark)
    addExternalMarks(this.view, [{ from: state.doc.line(r.start + 1).from, to: state.doc.line(r.endB).to }]);
  }

  private showRecovery(rec: Recovery): void {
    this.bannerState = "recovery";
    this.saver.pause();
    this.banner.show(
      {
        text: `Unsaved changes from ${relativeTime(rec.ts)} were recovered`,
        actions: [
          { label: "Restore", key: "r", run: () => this.restoreRecovery(rec) },
          { label: "Show changes", key: "d", run: () => this.banner.toggleDiff() },
          { label: "Discard", key: "x", run: () => this.discardRecovery() },
        ],
      },
      () => unifiedDiff(this.view.state.toText(rec.text).toJSON(), this.view.state.doc.toJSON()),
    );
  }

  private restoreRecovery(rec: Recovery): void {
    if (this.bannerState !== "recovery") return;
    const diskText = this.view.state.sliceDoc();
    this.replaceAll(rec.text);
    if (rec.baseMatchesDisk) {
      this.clearBanner();
      this.view.focus();
      return;
    }
    // The file changed since the journal: recovered text is mine, the opened text is the disk.
    this.diskText = diskText;
    this.diskHash = this.base;
    this.showConflict();
  }

  private discardRecovery(): void {
    if (this.bannerState !== "recovery") return;
    this.clearBanner();
    void Promise.resolve(this.o.transport.discardRecovery?.(this.path)).catch((e) => console.warn("discardRecovery failed", e));
  }

  private replaceAll(text: string): void {
    const state = this.view.state;
    if (state.sliceDoc() === text) return;
    this.view.dispatch({
      changes: { from: 0, to: state.doc.length, insert: text },
      annotations: [Transaction.addToHistory.of(true), isolateHistory.of("full")],
    });
  }

  /** Hash of the disk content the editor text derives from. */
  get base(): ContentHash {
    return this.saver.currentBase;
  }
  set base(h: ContentHash) {
    this.saver.setBase(h);
  }

  dirty(): boolean {
    return this.saver.dirty;
  }

  get bannerKind(): BannerState {
    return this.bannerState;
  }

  // --- core events -------------------------------------------------------

  onDocChanged(hash: ContentHash, text: string | null): void {
    if (hash === this.base && text !== null && this.bannerState === "none") return; // echo of our own save
    if (text === null) {
      this.diskText = null;
      this.diskHash = hash;
      this.showBinary();
      return;
    }
    if (this.dirty()) {
      this.diskText = text;
      this.diskHash = hash;
      this.showConflict();
      return;
    }
    // Clean: apply as one undoable transaction (synchronous, so the version cannot change meanwhile).
    this.applyDisk(text);
    this.base = hash;
    this.saver.markSynced(hash);
    this.clearBanner();
  }

  onDocMissing(): void {
    this.showMissing();
  }

  onDocMoved(path: string): void {
    this.path = path;
    this.o.onMoved?.(this);
  }

  /** The autosaver got a refused save (conflict or missing). */
  private onSaveConflict(): void {
    const info: ConflictInfo | null = this.saver.lastConflict;
    if (!info) return;
    if (info.kind === "missing") {
      this.showMissing();
      return;
    }
    this.diskHash = info.disk;
    this.diskText = info.diskText;
    if (info.diskText === null) this.showBinary();
    else this.showConflict();
  }

  // --- banner ------------------------------------------------------------

  private mineLines = (): string[] => this.view.state.doc.toJSON();
  private diskLines = (): string[] => this.view.state.toText(this.diskText ?? "").toJSON();

  private showConflict(): void {
    this.bannerState = "conflict";
    this.saver.pause();
    this.banner.show(
      {
        text: "Changed on disk",
        actions: [
          { label: "Show changes", key: "d", run: () => this.banner.toggleDiff() },
          { label: "Reload", key: "r", run: () => this.reload() },
          { label: "Keep mine", key: "k", run: () => this.keepMine() },
        ],
      },
      () => unifiedDiff(this.mineLines(), this.diskLines()),
    );
  }

  private showBinary(): void {
    this.bannerState = "binary";
    this.saver.pause();
    this.banner.show({
      text: "Changed on disk (not UTF-8 text)",
      actions: [
        { label: "Reload", key: "r", disabled: true, run: () => {} },
        { label: "Keep mine", key: "k", run: () => this.keepMine() },
      ],
    });
  }

  private showMissing(): void {
    this.bannerState = "missing";
    this.saver.pause();
    this.banner.show({
      text: "Deleted on disk",
      actions: [
        { label: "Save again", key: "s", run: () => this.saveAgain() },
        { label: "Close", key: "c", run: () => this.o.onCloseRequest?.(this) },
      ],
    });
  }

  private clearBanner(): void {
    const was = this.bannerState;
    this.bannerState = "none";
    this.diskText = null;
    this.diskHash = null;
    this.banner.hide();
    if (was !== "none") this.saver.resume();
  }

  // --- actions -----------------------------------------------------------

  /** Replaces the editor content with the disk text (one undoable transaction). */
  reload(): void {
    if (this.bannerState !== "conflict" || this.diskText === null || this.diskHash === null) return;
    const hash = this.diskHash;
    this.applyDisk(this.diskText);
    this.base = hash;
    this.saver.markSynced(hash);
    this.clearBanner();
    this.view.focus();
  }

  /** Overwrites the disk with the editor text. */
  async keepMine(): Promise<void> {
    if (this.bannerState === "none" || this.bannerState === "missing") return;
    if (this.diskHash !== null) this.base = this.diskHash;
    await this.saver.saveForced();
    this.afterForcedSave();
  }

  /** Recreates a file deleted on disk. */
  async saveAgain(): Promise<void> {
    if (this.bannerState !== "missing") return;
    await this.saver.saveForced();
    this.afterForcedSave();
  }

  private afterForcedSave(): void {
    // A refused forced save re-shows the banner through onSaveConflict; an error keeps it as is.
    const s = this.saver.status;
    if (s === "conflict" || s === "error") return;
    this.clearBanner();
  }

  // --- editor content ------------------------------------------------------

  /** Applies disk text as one transaction touching only the changed lines; adds marks. */
  private applyDisk(text: string): void {
    const state = this.view.state;
    const doc = state.doc;
    const lb = state.lineBreak;
    const newLines = state.toText(text).toJSON();
    const r = changedRegion(doc.toJSON(), newLines);
    if (r.endA === r.start && r.endB === r.start) return; // identical
    const joined = newLines.slice(r.start, r.endB).join(lb);
    let from: number;
    let to: number;
    let insert = joined;
    let mark: MarkRange | null = null;
    if (r.endA > r.start && r.endB > r.start) {
      from = doc.line(r.start + 1).from;
      to = doc.line(r.endA).to;
      mark = { from, to: from + joined.length };
    } else if (r.endB === r.start) {
      // Pure deletion of whole lines (with one adjacent line break).
      insert = "";
      if (r.start > 0) {
        from = doc.line(r.start).to;
        to = doc.line(r.endA).to;
      } else {
        from = 0;
        to = r.endA < doc.lines ? doc.line(r.endA + 1).from : doc.length;
      }
    } else if (r.start < doc.lines) {
      // Pure insertion before an existing line.
      from = to = doc.line(r.start + 1).from;
      insert = joined + lb;
      mark = { from, to: from + joined.length };
    } else {
      // Pure insertion after the last line.
      from = to = doc.length;
      insert = lb + joined;
      mark = { from: from + lb.length, to: from + insert.length };
    }
    this.view.dispatch({
      changes: { from, to, insert },
      // isolateHistory: never merge with neighbouring user edits, so one Ctrl+Z undoes exactly this change.
      annotations: [externalChange.of(true), Transaction.addToHistory.of(true), isolateHistory.of("full")],
      effects: addMarksEffects(mark ? [mark] : []),
    });
  }

  clearMarks(): void {
    clearExternalMarks(this.view);
  }

  dispose(): void {
    this.disposed = true;
    clearTimeout(this.journalTimer);
    this.saver.dispose();
    this.banner.dispose();
    this.view.destroy();
  }
}
