import { EditorView } from "@codemirror/view";
import { StateEffect, Text, Transaction } from "@codemirror/state";
import { isolateHistory } from "@codemirror/commands";
import type { ContentHash, DocId, DocMeta } from "../gen";
import type { Recovery } from "../gen/Recovery";
import type { ChangeOrigin } from "../gen/ChangeOrigin";
import { AutoSaver, type ConflictInfo, type ReplayResult, type SaveStatus, type SaveTransport } from "./autosave";
import { Banner, type BannerSpec } from "./banner";
import { changedRegion, lineHunks, merge3, unifiedDiff } from "./diff";
import { createEditor, setNotePath } from "./editor-view";
import { markSeenChanges, recoveryBanner, replaceAll } from "./recovery";
import { externalBoundary, externalBoundaryWatcher } from "./external-boundary";
import { recordOverwritten } from "./overwritten";
import { addMarksEffects, clearExternalMarks, externalChange, externalMarkCount, markInfo, type MarkRange } from "./marks";
import { CONFLICT_HINT, conflictText, registerChangeHost } from "./changes";
import { blockAt, conflictMode, findConflicts, gotoNextConflict, onConflictDocChange, setConflictMode, takeSide, type Side } from "./conflict";
import { showDiagnostics } from "./lint";
import type { DiagItem } from "../gen/DiagItem";
import { gitStore, upstreamName, type GitStore } from "../git/store";
import { dispatch } from "../ipc";
import { toast, toastAction, toastError } from "../shell/toast";
import { errorText } from "../util/error";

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
  /** Origin of the change behind `seenText` (when the app knows it). */
  seenOrigin?: ChangeOrigin | null;
  /** Dock panel id (stays stable when the file moves). */
  panelId?: string;
  onStatus?: (s: SaveStatus) => void;
  onError?: (e: unknown) => void;
  onFocus?: (c: EditorController) => void;
  /** Called when the file moved; the panel title and parameters follow. */
  onMoved?: (c: EditorController) => void;
  /** Called by the "Close" action of the deleted-on-disk banner. */
  onCloseRequest?: (c: EditorController) => void;
  /** Git state and the resolve command (the app-wide store and the core by default). */
  git?: GitHooks;
}

/** What the markers banner needs from git. */
export interface GitHooks {
  store(): GitStore;
  /** Stages the resolved file: `root` is the repository, `path` relative to it. */
  markResolved(root: string, path: string): Promise<void>;
}

export const defaultGitHooks: GitHooks = {
  store: gitStore,
  async markResolved(root, path) {
    const r = await dispatch({ type: "gitMarkResolved", data: { root, path } });
    if (r.type === "gitStatus") gitStore().set(r.data.repos);
  },
};

const JOURNAL_MS = 2000;

const stemOf = (path: string): string => (path.split("/").pop() ?? path).replace(/\.md$/, "");

type BannerState = "none" | "recovery" | "conflict" | "missing" | "binary" | "markers";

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
  /** Who wrote the disk text kept while a conflict banner is shown. */
  diskOrigin: ChangeOrigin | null = null;
  private offGit: (() => void) | null = null;
  private markersKey = "";
  private journalTimer: ReturnType<typeof setTimeout> | undefined;
  private disposed = false;
  private retired = false;
  /** Scroll offset of the editor while it last showed. */
  private scrollTop = 0;
  private scrollObserver: ResizeObserver | null = null;
  /** Disk text the editor last synced with (opened, saved, or adopted from disk): the base of reload marks. */
  private syncedText: string;
  /** Who wrote the text adopted last (D38), for the banner after an undo past it. */
  private adoptedOrigin: ChangeOrigin | null = null;
  /** The conflict banner shown is the "undid past an external change" one (D93). */
  private undoPast = false;
  /** Editor text before the oldest change that still has a mark (for "Show all changes"). */
  private baseline: string | null = null;

  constructor(private readonly o: ControllerOptions) {
    this.path = o.path;
    this.syncedText = o.text;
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
      onSaved: (text) => {
        this.syncedText = text;
      },
      onError: (e) => o.onError?.(e),
    });
    this.view = createEditor(this.host, o.text, o.meta, () => {
      this.saver.edited();
      this.scheduleJournal();
    }, o.path);
    this.view.dispatch({ effects: StateEffect.appendConfig.of(externalBoundaryWatcher(() => this.onUndoPast(), () => this.onUndoRestored())) });
    this.watchScroll();
    this.banner.setEscapeHandler(() => this.view.focus());
    this.view.dom.addEventListener("focusin", () => o.onFocus?.(this));
    this.view.dom.addEventListener("focusout", () => void this.saver.flush());
    registerChangeHost(this.view, { showAll: () => this.showAllChanges() });
    onConflictDocChange(this.view, () => this.syncMarkers());
    this.offGit = this.git().store().subscribe(() => this.syncMarkers());
    if (o.recovery) this.showRecovery(o.recovery);
    else if (o.seenText != null) {
      this.baseline = o.seenText;
      markSeenChanges(this.view, o.seenText, o.seenOrigin);
    }
    this.syncMarkers();
  }

  /**
   * A hidden tab is detached from the page and loses its scroll offset: remember it while the
   * editor is showing and put it back when the editor is attached and sized again.
   */
  private watchScroll(): void {
    const sc = this.view.scrollDOM;
    sc.addEventListener("scroll", () => {
      if (this.view.dom.isConnected) this.scrollTop = sc.scrollTop;
    });
    if (typeof ResizeObserver === "undefined") return;
    this.scrollObserver = new ResizeObserver(() => {
      if (!this.view.dom.isConnected || Math.abs(sc.scrollTop - this.scrollTop) < 1) return;
      sc.scrollTop = this.scrollTop;
      this.view.requestMeasure();
    });
    this.scrollObserver.observe(this.view.dom);
  }

  private git(): GitHooks {
    return this.o.git ?? defaultGitHooks;
  }

  // --- git merge conflicts -------------------------------------------------

  /** Shows, updates or hides the conflict banner and the block highlighting from git's state of this note. */
  private syncMarkers(): void {
    if (this.disposed) return;
    const at = this.git().store().conflictOf(this.path);
    const on = at !== null;
    this.setHighlight(on);
    if (!on) {
      if (this.bannerState === "markers") {
        this.markersKey = "";
        this.bannerState = "none";
        this.banner.hide();
      }
      return;
    }
    if (this.bannerState !== "none" && this.bannerState !== "markers") return; // another banner first; shown again when it clears
    const n = findConflicts(this.view.state).length;
    const upstream = upstreamName(at.repo);
    const key = `${upstream}|${n}`;
    if (this.bannerState === "markers" && this.markersKey === key) return;
    this.markersKey = key;
    this.bannerState = "markers";
    this.banner.show({
      text: `Merge conflict from git pull (${upstream}) — ${n === 0 ? "no markers left" : `${n} conflict${n === 1 ? "" : "s"}`}`,
      hint: "Mine is your local text, theirs the remote text. Esc returns to the editor.",
      actions: [
        { label: "Next conflict", key: "n", disabled: n === 0, run: () => void gotoNextConflict(this.view) },
        { label: "Take mine", key: "m", disabled: n === 0, run: () => void this.take("mine") },
        { label: "Take theirs", key: "t", disabled: n === 0, run: () => void this.take("theirs") },
        { label: "Mark resolved", key: "v", run: () => void this.markResolved() },
      ],
    });
  }

  private setHighlight(on: boolean): void {
    if (conflictMode(this.view.state) === on) return;
    // May run inside an editor update (document listener): dispatch afterwards.
    queueMicrotask(() => {
      if (!this.disposed && conflictMode(this.view.state) !== on) this.view.dispatch({ effects: setConflictMode.of(on) });
    });
  }

  /** Replaces the conflict block at the cursor by one side (one undoable edit). */
  take(side: Side): boolean {
    const b = blockAt(this.view.state);
    if (!b) {
      toast("Put the cursor in a conflict first (Next conflict jumps to the next one)");
      return false;
    }
    const ok = takeSide(this.view, b, side);
    this.view.focus();
    return ok;
  }

  /** Stages this note in git once no conflict markers are left. */
  async markResolved(): Promise<boolean> {
    const at = this.git().store().conflictOf(this.path);
    if (!at) return false;
    const n = findConflicts(this.view.state).length;
    if (n > 0) {
      toast(`${n} conflict${n === 1 ? "" : "s"} left: take mine or theirs for each, or edit the markers away`);
      return false;
    }
    await this.saver.flush();
    if (this.saver.status !== "clean") {
      toastError("Not marked resolved: the note is not saved yet", "Wait for it to save (or fix the save error) and try again.");
      return false;
    }
    try {
      await this.git().markResolved(at.repo.root, at.rel);
    } catch (e) {
      toastError(`Not marked resolved: ${errorText(e)}`);
      return false;
    }
    this.syncMarkers();
    return true;
  }

  /** Shows the diff from before the unseen changes to the editor text (the banner's diff pane). */
  showAllChanges(): void {
    if (this.bannerState !== "none" || this.baseline === null) return;
    const before = this.view.state.toText(this.baseline).toJSON();
    this.banner.show(
      {
        text: "Changes since you last looked",
        actions: [{ label: "Close", key: "c", run: () => this.banner.hide() }],
      },
      () => unifiedDiff(before, this.view.state.doc.toJSON()),
    );
    this.banner.diffPane.hidden = true;
    this.banner.toggleDiff();
  }

  // --- journal -----------------------------------------------------------

  private scheduleJournal(): void {
    if (this.disposed) return;
    clearTimeout(this.journalTimer);
    this.journalTimer = setTimeout(() => void this.journalNow(), JOURNAL_MS);
  }

  /** Writes the journal if the document is dirty (never while clean or while a recovery is pending). */
  async journalNow(): Promise<void> {
    clearTimeout(this.journalTimer);
    this.journalTimer = undefined;
    if (this.disposed || this.bannerState === "recovery" || !this.saver.dirty) return;
    try {
      await this.o.transport.journal?.(this.docId, this.base, this.view.state.sliceDoc(), this.saver.currentVersion);
    } catch (e) {
      console.warn("journal failed", e);
    }
  }

  // --- recovery and seen marks -------------------------------------------

  private showRecovery(rec: Recovery): void {
    const { spec, diff } = recoveryBanner(rec, this.view, this.banner, {
      restore: () => this.restoreRecovery(rec),
      discard: () => this.discardRecovery(),
    });
    this.setBanner("recovery", spec, diff);
  }

  private restoreRecovery(rec: Recovery): void {
    if (this.bannerState !== "recovery") return;
    const diskText = this.view.state.sliceDoc();
    replaceAll(this.view, rec.text);
    if (rec.baseMatchesDisk) {
      this.clearBanner();
      this.view.focus();
      return;
    }
    // The file changed since the journal: recovered text is mine, the opened text is the disk.
    this.diskText = diskText;
    this.diskHash = this.base;
    this.diskOrigin = this.o.seenOrigin ?? null;
    this.showConflict();
  }

  private discardRecovery(): void {
    if (this.bannerState !== "recovery") return;
    this.clearBanner();
    void Promise.resolve(this.o.transport.discardRecovery?.(this.path)).catch((e) => console.warn("discardRecovery failed", e));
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

  onDocChanged(hash: ContentHash, text: string | null, origin?: ChangeOrigin): void {
    if (this.retired) return;
    // Echo of our own save (also while a recovery or missing banner is shown: it must stay).
    if (hash === this.base && text !== null && ["none", "recovery", "missing"].includes(this.bannerState)) return;
    if (text === null) {
      this.diskText = null;
      this.diskHash = hash;
      this.showBinary();
      return;
    }
    if (this.dirty()) {
      if (this.adoptByMerge(hash, text, origin ?? null)) return;
      this.diskText = text;
      this.diskHash = hash;
      this.diskOrigin = origin ?? null;
      this.showConflict();
      return;
    }
    // Clean: apply as one undoable transaction (synchronous, so the version cannot change meanwhile).
    const adopted = origin ?? { kind: "external", op: null, client: null, at: Date.now() };
    this.applyDisk(text, adopted);
    this.syncedText = text;
    this.adoptedOrigin = adopted;
    this.base = hash;
    this.saver.markSynced(hash);
    this.clearBanner();
  }

  /** The core replayed the save it queued during a git operation. */
  async onSaveReplayed(version: number, outcome: ReplayResult, hash: ContentHash | null): Promise<void> {
    await this.saver.replayed(version, outcome, hash);
  }

  /** The note is leaving the editor on purpose (deleted in the app): ignore what the disk does from now on. */
  retire(): void {
    this.retired = true;
    this.saver.pause();
  }

  onDocMissing(): void {
    if (this.retired) return;
    this.showMissing();
  }

  onDocMoved(path: string): void {
    this.path = path;
    setNotePath(this.view, path);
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
    if (info.diskText !== null && this.adoptByMerge(info.disk, info.diskText, info.origin ?? null)) return;
    this.diskHash = info.disk;
    this.diskText = info.diskText;
    this.diskOrigin = info.origin ?? null;
    if (info.diskText === null) this.showBinary();
    else this.showConflict();
  }

  // --- banner ------------------------------------------------------------

  private mineLines = (): string[] => this.view.state.doc.toJSON();
  private diskLines = (): string[] => this.view.state.toText(this.diskText ?? "").toJSON();

  /** Shows a banner and pauses autosave until it is cleared. */
  private setBanner(state: Exclude<BannerState, "none">, spec: BannerSpec, diff?: () => string[], legend?: BannerSpec["legend"]): void {
    this.bannerState = state;
    this.saver.pause();
    this.banner.show(legend ? { ...spec, legend } : spec, diff);
  }

  private showConflict(undoPast = false): void {
    this.undoPast = undoPast;
    const who = this.diskOrigin?.client ?? "the other program";
    this.setBanner(
      "conflict",
      {
        text: undoPast ? `You undid past ${who}'s change; autosave is paused` : conflictText(this.diskOrigin),
        hint: undoPast ? `Return to disk version takes ${who}'s text back. Keep this version saves yours; ${who}'s text is kept as a copy. Esc returns to the editor.` : CONFLICT_HINT,
        actions: [
          { label: "Show changes", key: "d", run: () => this.banner.toggleDiff() },
          { label: undoPast ? "Return to disk version" : "Reload", key: "r", run: () => this.reload() },
          { label: undoPast ? "Keep this version" : "Keep mine", key: "k", run: () => this.keepMine() },
        ],
      },
      () => unifiedDiff(this.mineLines(), this.diskLines()),
      undoPast ? undefined : { del: "your unsaved text", add: `${who === "the other program" ? "the version" : `${who}'s version`} on disk` },
    );
  }

  private showBinary(): void {
    this.setBanner("binary", {
      text: "Changed on disk (not UTF-8 text)",
      actions: [
        { label: "Reload", key: "r", disabled: true, run: () => {} },
        { label: "Keep mine", key: "k", run: () => this.keepMine() },
      ],
    });
  }

  private showMissing(): void {
    this.setBanner("missing", {
      text: "This note was deleted outside the app",
      actions: [
        { label: "Save again", key: "s", run: () => this.saveAgain() },
        { label: "Close", key: "c", run: () => this.o.onCloseRequest?.(this) },
      ],
    });
  }

  private clearBanner(): void {
    const was = this.bannerState;
    this.bannerState = "none";
    this.undoPast = false;
    this.diskText = null;
    this.diskHash = null;
    this.diskOrigin = null;
    this.banner.hide();
    if (was !== "none" && was !== "markers") this.saver.resume();
    this.syncMarkers();
  }

  // --- automatic merge ------------------------------------------------------

  /**
   * The disk changed while the editor holds unsaved edits: when the two sides changed different
   * lines, applies the disk's hunks to the editor text (3-way line merge against the text last
   * synced with the disk) and keeps the unsaved edits for the next save, based on the new disk
   * hash. Nothing of either side is dropped; overlapping changes return false and nothing changes.
   */
  private adoptByMerge(hash: ContentHash, text: string, origin: ChangeOrigin | null): boolean {
    if (this.bannerState === "recovery" || this.bannerState === "missing" || this.bannerState === "binary" || this.undoPast) return false;
    const state = this.view.state;
    const mineText = state.sliceDoc();
    const mine = state.doc.toJSON();
    const r = merge3(state.toText(this.syncedText).toJSON(), mine, state.toText(text).toJSON());
    if (!r.ok) return false;
    const adopted = origin ?? { kind: "external", op: null, client: null, at: Date.now() };
    const doc = state.doc;
    const lb = state.lineBreak;
    const merged = Text.of(r.merged);
    const marks: MarkRange[] = [];
    const changes = r.hunks.map((h) => {
      const prev = h.to > h.from ? doc.sliceString(doc.line(h.from + 1).from, doc.line(h.to).to) : null;
      const joined = h.lines.join(lb);
      if (h.lines.length > 0) {
        const from = merged.line(h.mergedFrom + 1).from;
        marks.push({ from, to: merged.line(h.mergedFrom + h.lines.length).to, info: markInfo(adopted, prev, joined) });
      }
      if (h.to > h.from && h.lines.length > 0) return { from: doc.line(h.from + 1).from, to: doc.line(h.to).to, insert: joined };
      if (h.lines.length === 0) {
        // Pure deletion of whole lines (with one adjacent line break).
        return h.from > 0 ? { from: doc.line(h.from).to, to: doc.line(h.to).to } : { from: 0, to: h.to < doc.lines ? doc.line(h.to + 1).from : doc.length };
      }
      return h.from < doc.lines ? { from: doc.line(h.from + 1).from, insert: joined + lb } : { from: doc.length, insert: lb + joined };
    });
    const keep = adopted.kind === "local" ? [] : marks;
    if (keep.length > 0 && (this.baseline === null || externalMarkCount(this.view) === 0)) this.baseline = mineText;
    if (changes.length > 0) {
      this.view.dispatch({
        changes,
        annotations: [externalChange.of(true), Transaction.addToHistory.of(true), isolateHistory.of("full")],
        effects: addMarksEffects(keep),
      });
    }
    this.syncedText = text;
    this.adoptedOrigin = adopted;
    this.base = hash;
    if (this.bannerState === "conflict") this.clearBanner();
    this.saver.lastConflict = null;
    if (this.view.state.sliceDoc() === text) this.saver.markSynced(hash);
    else {
      this.saver.resume();
      this.saver.edited();
    }
    if (changes.length > 0) {
      const who = adopted.client ?? "the other program";
      toast(`Merged ${who}'s change into ${stemOf(this.path)}`, 5000);
    }
    return true;
  }

  // --- actions -----------------------------------------------------------

  /**
   * Replaces the editor content with the disk text as one undoable external boundary (D93).
   * The marks show what the disk text changed against the text the user last synced with, with the
   * origin of that change; the user's discarded edit stays recoverable with Ctrl+Z.
   */
  reload(): void {
    if (this.bannerState !== "conflict" || this.diskText === null || this.diskHash === null) return;
    const hash = this.diskHash;
    const text = this.diskText;
    const wasUndoPast = this.undoPast;
    const origin = this.diskOrigin ?? { kind: "external", op: null, client: null, at: Date.now() };
    this.applyDisk(text, origin, { boundary: true, against: this.syncedText });
    this.syncedText = text;
    this.adoptedOrigin = origin;
    this.base = hash;
    this.saver.markSynced(hash);
    this.clearBanner();
    this.view.focus();
    if (!wasUndoPast) toast("Your unsaved edits were replaced. Ctrl+Z restores them.", 6000);
  }

  /** The undo history popped a Reload: the text is older than the disk text that was adopted. */
  private onUndoPast(): void {
    if (this.disposed || (this.bannerState !== "none" && this.bannerState !== "markers")) return;
    if (this.view.state.sliceDoc() === this.syncedText) return;
    this.diskText = this.syncedText;
    this.diskHash = this.base;
    this.diskOrigin = this.adoptedOrigin;
    this.showConflict(true);
  }

  /** A redo brought the adopted disk text back. */
  private onUndoRestored(): void {
    if (!this.undoPast || this.bannerState !== "conflict" || this.view.state.sliceDoc() !== this.syncedText) return;
    this.clearBanner();
    this.saver.markSynced(this.base);
  }

  /**
   * Overwrites the disk with the editor text (D92). The base stays the pre-conflict one, so the
   * core keeps the overwritten external text as a conflict copy; the overwrite is also listed
   * in Changes (Restore).
   */
  async keepMine(): Promise<void> {
    if (this.bannerState === "none" || this.bannerState === "missing") return;
    const lost = this.bannerState === "conflict" && this.diskText !== null ? { text: this.diskText, origin: this.diskOrigin } : null;
    await this.saver.saveForced();
    if (!this.afterForcedSave() || !lost) return;
    recordOverwritten({ path: this.path, origin: lost.origin, text: lost.text });
    const who = lost.origin?.client ?? "The other program";
    // One toast (the core stays silent about the conflict copy of a forced save).
    toastAction(
      `Kept your version of ${stemOf(this.path)}. ${who}'s text is saved as a copy (see Changes).`,
      { label: "Undo", run: () => this.restoreText(lost.text) },
      { ms: 10000 },
    );
  }

  /** Puts an overwritten external text back as one undoable, saved edit ("Restore" in Changes). */
  restoreText(text: string): void {
    const doc = this.view.state.doc;
    if (doc.sliceString(0, doc.length, this.view.state.lineBreak) === text) return;
    this.view.dispatch({ changes: { from: 0, to: doc.length, insert: this.view.state.toText(text) }, userEvent: "input.restore" });
  }

  /** Recreates a file deleted on disk. */
  async saveAgain(): Promise<void> {
    if (this.bannerState !== "missing") return;
    await this.saver.saveForced();
    this.afterForcedSave();
  }

  /** Clears the banner after a forced save; false if the save was refused or failed. */
  private afterForcedSave(): boolean {
    // A refused forced save re-shows the banner through onSaveConflict; an error keeps it as is.
    const s = this.saver.status;
    if (s === "conflict" || s === "error") return false;
    this.clearBanner();
    return true;
  }

  // --- editor content ------------------------------------------------------

  /** Applies disk text as one transaction touching only the changed lines; adds marks. */
  private applyDisk(text: string, origin: ChangeOrigin, opts: { boundary?: boolean; against?: string } = {}): void {
    const state = this.view.state;
    const doc = state.doc;
    const lb = state.lineBreak;
    const newLines = state.toText(text).toJSON();
    const r = changedRegion(doc.toJSON(), newLines);
    if (r.endA === r.start && r.endB === r.start) return; // identical
    const local = origin.kind === "local"; // the user's own action: applied, never marked
    const joined = newLines.slice(r.start, r.endB).join(lb);
    let from: number;
    let to: number;
    let insert = joined;
    let mark: MarkRange | null = null;
    if (r.endA > r.start && r.endB > r.start) {
      from = doc.line(r.start + 1).from;
      to = doc.line(r.endA).to;
      mark = { from, to: from + joined.length, info: markInfo(origin, doc.sliceString(from, to), joined) };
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
      mark = { from, to: from + joined.length, info: markInfo(origin, null, joined) };
    } else {
      // Pure insertion after the last line.
      from = to = doc.length;
      insert = lb + joined;
      mark = { from: from + lb.length, to: from + insert.length, info: markInfo(origin, null, joined) };
    }
    let marks: MarkRange[] = mark ? [mark] : [];
    if (opts.against !== undefined) marks = this.marksAgainst(opts.against, newLines, origin);
    else if (mark && r.endA > r.start && r.endB > r.start) {
      // A changed region with unchanged lines inside is several hunks, each with its own card (ux4#16).
      const hunks = this.marksAgainst(state.sliceDoc(), newLines, origin);
      if (hunks.length > 1) marks = hunks;
    }
    if (local) marks = [];
    if (marks.length > 0 && (this.baseline === null || externalMarkCount(this.view) === 0)) this.baseline = opts.against ?? this.view.state.sliceDoc();
    this.view.dispatch({
      changes: { from, to, insert },
      // isolateHistory: never merge with neighbouring user edits, so one Ctrl+Z undoes exactly this change.
      annotations: [externalChange.of(true), Transaction.addToHistory.of(true), isolateHistory.of("full"), ...(opts.boundary ? [externalBoundary.of(true)] : [])],
      effects: addMarksEffects(marks),
    });
  }

  /** One mark per run of lines of `newLines` (the whole new document) that differs from `against`; deletions get none. */
  private marksAgainst(against: string, newLines: string[], origin: ChangeOrigin): MarkRange[] {
    const before = this.view.state.toText(against).toJSON();
    const next = Text.of(newLines);
    const lb = this.view.state.lineBreak;
    const out: MarkRange[] = [];
    for (const h of lineHunks(before, newLines)) {
      if (h.bTo <= h.bFrom) continue;
      const from = next.line(h.bFrom + 1).from;
      const to = next.line(h.bTo).to;
      const prev = h.aTo > h.aFrom ? before.slice(h.aFrom, h.aTo).join(lb) : null;
      out.push({ from, to, info: markInfo(origin, prev, next.sliceString(from, to, lb)) });
    }
    return out;
  }

  /**
   * Lint findings of the text saved as `version`: shown only while the editor still holds
   * that text (any edit since bumps the version), otherwise dropped; the next save lints again.
   */
  onDiagnostics(version: number, items: DiagItem[]): void {
    if (this.disposed || this.saver.currentVersion !== version) return;
    showDiagnostics(this.view, items);
  }

  /** Asks the core to lint the text as it is now (when the note opens, and before "Show Problems"); the findings arrive as an event. */
  requestLint(): void {
    if (this.disposed) return;
    void dispatch({ type: "lintDoc", data: { id: this.docId, version: this.saver.currentVersion, text: this.view.state.sliceDoc() } }).catch(() => {});
  }

  clearMarks(): void {
    clearExternalMarks(this.view);
  }

  dispose(): void {
    this.disposed = true;
    this.offGit?.();
    this.scrollObserver?.disconnect();
    clearTimeout(this.journalTimer);
    this.saver.dispose();
    this.banner.dispose();
    this.view.destroy();
  }
}
