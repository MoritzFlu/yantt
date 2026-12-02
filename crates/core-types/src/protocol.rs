//! Protocol between the UI and the core. TypeScript bindings are generated into
//! `ui/src/gen/` by `cargo test -p yantt-core-types` (see `.cargo/config.toml`).
//!
//! `u64` fields are exported as TS `number`: versions stay far below 2^53.

use crate::{
    ContentHash, DocId, DocMeta, TodoGroup, TodoItem, TodoQuery, TodoRef, TodoSettings, TodoWrite,
    VaultPath,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// A secret string (an access token). Its `Debug` output is redacted, it is
/// never echoed in replies or events, and its buffer is overwritten on drop.
#[derive(Clone, PartialEq, Eq, TS)]
#[ts(export, type = "string")]
pub struct Secret(String);

impl Serialize for Secret {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Self)
    }
}

impl Secret {
    /// Wraps `s`.
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }

    /// The secret text; handle with care (stdin of a credential helper only).
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(***)")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        let mut b = std::mem::take(&mut self.0).into_bytes();
        b.fill(0);
        std::hint::black_box(&b);
    }
}

/// Commands from the UI to the core. Serialised as `{"type": "...", "data": {...}}`.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum Cmd {
    /// App state needed at startup: vault (if configured) and theme.
    GetStartup,
    /// Use `path` (absolute) as the notes folder; runs first-run setup.
    OpenVault { path: String },
    /// List a directory; `None` is the vault root.
    ListDir { dir: Option<VaultPath> },
    /// Open a note.
    Open { path: VaultPath },
    /// Save `text` for document `id`. `base` is the hash of the disk content the
    /// text derives from; `force` writes even if the disk differs or the file is gone.
    Save {
        id: DocId,
        #[ts(type = "number")]
        version: u64,
        base: ContentHash,
        force: bool,
        text: String,
    },
    /// Close a document.
    Close { id: DocId },
    /// Journal the unsaved `text` of document `id` (crash recovery). `base` is the
    /// hash of the disk content the text derives from.
    Journal {
        id: DocId,
        base: ContentHash,
        text: String,
        /// Editor document version the text belongs to (orders journal writes
        /// against each other and against saves).
        #[ts(type = "number")]
        version: u64,
    },
    /// Drop the recovery journal of `path` (the UI resolved or declined it).
    DiscardRecovery { path: VaultPath },
    /// Switch to a builtin theme and remember it as the session override (quick toggle).
    SetTheme { id: String },
    /// Switch to a theme without remembering it (the system-appearance default).
    PreviewTheme { id: String },
    /// The saved layouts of the open vault.
    GetLayouts,
    /// Save a layout of the open vault: `name` `None` is the current layout.
    SaveLayout {
        name: Option<String>,
        #[ts(type = "unknown")]
        layout: serde_json::Value,
    },
    /// Fetch a named layout of the open vault.
    LoadLayout { name: String },
    /// Delete a named layout of the open vault.
    DeleteLayout { name: String },
    /// Spike: clipboard image to `assets/`.
    PasteImage { note: VaultPath },
    /// Files dropped on a note: images go to `assets/` (unless already in the vault),
    /// other files are only linked. Images over 20 MB come back as `confirm` and are
    /// copied only when sent again with `allow_large`.
    DropFiles {
        note: VaultPath,
        paths: Vec<String>,
        allow_large: bool,
    },
    /// Record a UI timing metric.
    ReportMetric { name: String, value_ms: f64 },
    /// Return recorded metrics.
    GetMetrics,
    /// The current user configuration (also pushed as `configChanged`).
    GetConfig,
    /// The UI has flushed its notes after `flushRequested { id }`.
    FlushDone {
        #[ts(type = "number")]
        id: u64,
    },
    /// Whether closing the window hides it to the tray (also pushed as `trayChanged`).
    TrayStatus,
    /// Take the commands chosen in the tray menu that the UI has not run yet
    /// (announced by `trayCommands`).
    TakeTrayCommands,
    /// Builtin and user themes.
    ListThemes,
    /// Make sure a configuration file exists (writing a commented default) and
    /// return its absolute path.
    OpenConfigFile { which: ConfigFileKind },
    /// The settings schema with the current values and the file hashes. Replies `settings`.
    GetSettings,
    /// Applies `edits` to one settings file (compare-and-swap on `expect`, the hash from
    /// `settings`). Validation errors come back per field in `settingsWritten`; the file
    /// is untouched unless `ok`. The config watcher applies the change live.
    SetSettings {
        file: crate::SettingsFile,
        expect: ContentHash,
        edits: Vec<crate::SettingEdit>,
    },
    /// The text of a settings file (a missing one as its commented default, not created).
    /// Replies `configText`.
    ReadConfigText { file: crate::SettingsFile },
    /// Replaces a whole settings file (plain-text editor). Validated like `setSettings`
    /// (syntax and the typed sections); compare-and-swap on `expect`. Replies `settingsWritten`.
    WriteConfigText {
        file: crate::SettingsFile,
        expect: ContentHash,
        text: String,
    },
    /// Contacts the configured Zotero URL. Replies `connectionTest`.
    TestZotero,
    /// Drops the quick-toggle theme of this session (state file); the theme of
    /// `config.toml` applies again. Replies `ok`.
    ClearThemeOverride,
    /// Show a file or folder of the vault in the system file manager (D-Bus
    /// `FileManager1`, then `xdg-open` of the parent folder). Replies `ok`.
    ShowInFileManager { path: VaultPath },
    /// Run the user command `name` without a shell. `file` is the active note,
    /// `selection` the selected text; both fill `{file}` and `{selection}`.
    /// Replies `Ok` at once; the result arrives as `commandFinished`.
    RunUserCommand {
        name: String,
        file: Option<VaultPath>,
        selection: Option<String>,
    },
    /// Background jobs (queued, running and recently finished). Replies `jobs`.
    JobList,
    /// Cancel a queued or running job (a running one has its process group killed).
    /// Replies `ok`.
    JobCancel { id: u32 },
    /// Plot markers of `note` with their state. `text` is the editor text (it may be
    /// unsaved); files are hashed from disk. Replies `plotStatus`.
    PlotStatus { note: VaultPath, text: String },
    /// Run plot marker number `index` of `note`. A script that is new or changed
    /// since it was trusted is not run: the reply is `plotNeedsConfirm`; send the
    /// same command again with its `hash` as `confirm` to trust and run it. Replies
    /// `jobStarted`.
    PlotRun {
        note: VaultPath,
        text: String,
        index: u32,
        confirm: Option<String>,
    },
    /// Write the `.bib` of the notes cited by `scope` (a note or a folder) to `target`
    /// (a vault path; an existing file is replaced only if it is not newer than what
    /// we read). Replies `bibExported`.
    ExportBib { scope: VaultPath, target: VaultPath },
    /// Overleaf repositories and the export subfolder. Replies `exportTargets`.
    ExportTargets,
    /// Convert `note` with Pandoc into `target_dir` (a vault folder). Replies `jobStarted`.
    ExportPandoc {
        note: VaultPath,
        format: crate::ExportFormat,
        target_dir: VaultPath,
    },
    /// Search the index (query syntax of `yantt search`). Replies `searchResults`;
    /// while the index is still being built the hits are empty and `indexing` is set.
    Search { query: String, limit: u32 },
    /// All notes with title, type, topics and modification time (quick-open).
    /// Replies `notes`; empty with `indexing` set while the index is built.
    ListNotes,
    /// Counts per `type` and per topic, plus the number of notes in `inbox/`.
    /// Replies `facets`; empty with `indexing` set while the index is built.
    Facets,
    /// Notes linking to `path`. Replies `backlinks`.
    Backlinks { path: VaultPath },
    /// The headings of a note on disk (quick-open `note#heading`). Replies `headings`.
    Headings { path: VaultPath },
    /// Create an inbox note (same code path as `yantt capture`) and open it.
    /// Replies `opened`; fails with `busy` while the index is being built.
    Capture {
        title: String,
        #[serde(rename = "type")]
        #[ts(rename = "type")]
        type_: Option<String>,
        topics: Vec<String>,
        body: Option<String>,
    },
    /// Set, replace or delete (`value` null) one frontmatter key of a note on disk
    /// (compare-and-swap on `expect`, the hash of the whole file). Replies `written`;
    /// a stale hash fails with `io` and the current hash in the message.
    SetMeta {
        path: VaultPath,
        expect: ContentHash,
        key: String,
        value: Option<MetaInput>,
    },
    /// Rename a note (links to it are fixed). `expect` is the hash it must have.
    /// Replies `moved`.
    Move {
        from: VaultPath,
        to: VaultPath,
        expect: Option<ContentHash>,
    },
    /// Create an empty folder (and missing parents) that must not exist yet. Replies `ok`.
    Mkdir { path: VaultPath },
    /// Rename or move a folder: every note in it is moved with its links fixed, other
    /// files are moved along. `to` must not exist. Replies `folderMoved`.
    MoveDir { from: VaultPath, to: VaultPath },
    /// Move a note or a folder to the vault's trash (`.trash/`, D104), keeping it
    /// restorable. Replies `trashed`.
    Trash { path: VaultPath },
    /// Put a trashed item back where it was (the undo of `trash`). Fails if the old
    /// place is taken. Replies `restored`.
    Restore { trash: String, to: VaultPath },
    /// List what the trash holds, newest first. Replies `trashItems`.
    TrashList,
    /// Delete one trashed item for good (`trash` is its id). Replies `ok`.
    TrashPurge { trash: String },
    /// Create a note that must not exist from `templates/<template>.md` (default
    /// `note`) with `{{title}}` (default the file stem). Replies `created`; fails with
    /// `busy` while indexing.
    CreateNote {
        path: VaultPath,
        template: Option<String>,
        title: Option<String>,
    },
    /// Render `templates/<name>.md`. Replies `template`; `busy` while indexing.
    RenderTemplate { name: String, title: Option<String> },
    /// Completion candidates for what the user typed after `[[`. Replies
    /// `candidates`; empty with `indexing` set while the index is built.
    Complete { kind: CompleteKind, prefix: String },
    /// Answer to a `contextRequest` event: the active note, selection and cursor line.
    ContextReply {
        #[ts(type = "number")]
        id: u64,
        path: Option<VaultPath>,
        selection: Option<String>,
        cursor_line: Option<u32>,
    },
    /// Compare every open document's file with what the core last saw and report
    /// differences as `docChanged` / `docMissing` events (call on window focus: a
    /// writer that swaps the file atomically can escape the file watcher). Replies `ok`.
    CheckOpenDocs,
    /// Which `claude` program would start and where, and whether it is confirmed.
    /// Replies `claudeInfo`.
    ClaudeInfo,
    /// The user agreed to run the `claude` program at `path` (the path `claudeInfo`
    /// reported). Replies `ok`.
    ClaudeConfirm { path: String },
    /// Lint `text` as version `version` of document `id` and send the findings as a
    /// `diagnostics` event (the editor asks when a note opens). Replies `ok`.
    LintDoc {
        id: DocId,
        #[ts(type = "number")]
        version: u64,
        text: String,
    },
    /// Closed notes whose file differs from what the user last saw (their seen
    /// snapshot), newest first. Replies `changedNotes`; empty with `indexing` set
    /// while the index is built.
    ChangedNotes,
    /// Record the current text of `path` as seen (the "Keep all" of a closed note).
    /// Replies `ok`.
    MarkSeen { path: VaultPath },
    /// Status of all repositories of the vault. Replies `gitStatus`.
    GitStatus,
    /// Opt the vault root in to automatic backup commits (it must already be a
    /// git repository). Replies `gitStatus`.
    GitEnableBackup,
    /// Create a git repository (branch `main`) in the notes folder when there is
    /// none. Replies `gitStatus`.
    GitInit,
    /// Set the address of `origin` of the notes folder's repository (added when
    /// missing). Replies `gitStatus`.
    GitSetRemote { url: String },
    /// Set `user.name` and `user.email` for repo `root` only (repository-local).
    /// Replies `gitStatus`.
    GitSetIdentity {
        root: String,
        name: String,
        email: String,
    },
    /// Commit all changes of repo `root` (vault-relative, empty for the vault root)
    /// with `message`; while a merge is in progress this completes it. Replies `gitStatus`.
    GitCommit { root: String, message: String },
    /// Fetch and merge the upstream. Fast-forwards if possible; a diverged backup
    /// repo is merged and committed; a diverged shared repo is merged with `message`
    /// as the merge commit (without it the merge stays staged for `gitCompleteMerge`).
    /// Replies `gitStatus`.
    GitPull {
        root: String,
        message: Option<String>,
    },
    /// Push the current branch. Replies `gitStatus`.
    GitPush { root: String },
    /// Fetch the upstream. Replies `gitStatus`.
    GitFetch { root: String },
    /// Mark a conflicted file as resolved (refused while it still has conflict
    /// markers). Replies `gitStatus`.
    GitMarkResolved { root: String, path: String },
    /// Commit the merge in progress (all conflicts must be resolved). Replies `gitStatus`.
    GitCompleteMerge { root: String, message: String },
    /// Abandon the merge in progress. Replies `gitStatus`.
    GitAbortMerge { root: String },
    /// Clone the Overleaf project `url` (`https://git.overleaf.com/<id>`) into
    /// `overleaf/<name>` as a shared repository; `token` is the Overleaf git
    /// authentication token (kept in the keyring or a private file, never echoed).
    /// Replies `gitStatus`.
    OverleafAdd {
        url: String,
        name: String,
        token: Secret,
    },
    /// The folder `overleafAdd` would clone a project named `name` into. Replies
    /// `overleafFolder`.
    OverleafFolder { name: String },
    /// Export to Overleaf: pull, commit all changes of the Overleaf repo `root`
    /// with `message` and push. Replies `gitStatus`.
    OverleafPush { root: String, message: String },
    /// Step 1 of adding a plain git repository: clone `url` without file contents
    /// into a staging folder (nothing appears in the vault) and list its top-level
    /// folders. `dest` is the vault-relative folder it will get; `token` is an
    /// optional https access token (kept in the keyring or a private file, never
    /// echoed). Starts a job and replies `jobStarted`; the folders arrive as the
    /// event `repoPrepared`, a failure or cancellation as the job's state.
    RepoPrepare {
        url: String,
        dest: String,
        token: Option<Secret>,
    },
    /// Step 2: download the files of `folders` (none: everything), move the
    /// clone to its `dest` and register it with `mode` in `.notes.toml`.
    /// `prepare` is the id of `repoPrepared`. Starts a job and replies
    /// `jobStarted`; the end arrives as the event `repoAdded`.
    RepoFinish {
        prepare: String,
        mode: GitMode,
        folders: Vec<String>,
        /// The metadata level to record (`None`: the default of the mode).
        metadata: Option<GitMetadata>,
    },
    /// What "Strip YANTT metadata" would change in the notes under the folder
    /// `scope` (`""`: the whole vault). Writes nothing. Replies `stripPreview`.
    StripPreview { scope: String, kinds: StripKinds },
    /// Strip the previewed notes: each only if it is still as previewed
    /// (`expect`), else it is skipped. Replies `stripApplied`.
    StripApply {
        files: Vec<StripTarget>,
        kinds: StripKinds,
    },
    /// Move the folder of the nested repository `root` to `to` (vault-relative,
    /// must not exist, same file system) and update `.notes.toml`. Open notes in
    /// it follow (`docMoved`), then `repoMoved`. Refused while it has unsaved
    /// notes, a merge or a git operation, or any job runs. Replies `gitStatus`.
    RepoMove { root: String, to: String },
    /// Change the commit mode and metadata level of the nested repository `root`
    /// in `.notes.toml` (comments kept). `expectMode`/`expectMetadata` are the
    /// values the dialog showed: if the file says something else now, nothing is
    /// written (`stale`). A new mode with an unset level writes the level
    /// shown, so that the mode's default does not change it. Replies `gitStatus`.
    RepoEdit {
        root: String,
        expect_mode: GitMode,
        expect_metadata: GitMetadata,
        mode: GitMode,
        metadata: GitMetadata,
    },
    /// Throw away a prepared clone (the dialog was closed). Replies `ok`.
    RepoDiscard { prepare: String },
    /// The top-level folders of the repository `root` and the ones it checks out
    /// (`None`: everything). Replies `repoFolders`.
    RepoFolders { root: String },
    /// Change the folders repository `root` checks out (none: everything). A
    /// folder with modified, untracked or ignored files is not dropped. Starts a
    /// job and replies `jobStarted`.
    RepoSetFolders { root: String, folders: Vec<String> },
    /// Answer to a `gitFlushRequest`: all dirty documents of that repo are saved.
    GitFlushDone {
        #[ts(type = "number")]
        id: u64,
    },
    /// Fuzzy search of the bibliography (Zotero via Better BibTeX; the local cache
    /// or the configured export file when Zotero is not running). Asks Zotero for
    /// just this query and answers from what is known; the full library is fetched
    /// once per session and on `citeRefreshLibrary`. Replies `citeResults`.
    CiteSearch { query: String, limit: u32 },
    /// Fetch the whole library from Zotero in the background (the palette command
    /// "Citations: Refresh Library"). Replies `ok`; a toast reports a slow Zotero.
    CiteRefreshLibrary,
    /// One bibliography entry by citation key. Replies `citeInfo`.
    CiteInfo { citekey: String },
    /// Open the PDF of the entry in Zotero (`zotero://open-pdf/...` through
    /// `xdg-open`). Replies `ok`; fails if there is no PDF or no opener.
    CiteOpenPdf { citekey: String },
    /// Create the literature note `<zotero.literature_dir>/<citekey>.md`, or find the
    /// existing one (never overwritten). Replies `literatureNote`.
    CiteLiteratureNote { citekey: String },
    /// Tasks matching `query`, from the index. Replies `todos`.
    TodoList { query: TodoQuery },
    /// Groups, statuses and today's date. Replies `todoGroups`.
    TodoGroups,
    /// Parse a date as typed (`fri`, `+3d`, `12-03`, ...) with the same code as the
    /// CLI. Replies `todoDate` (`date` null if it cannot be read).
    TodoParseDate { input: String },
    /// Append a task to a group (default group when absent), under compare-and-swap
    /// with retries; `scheduled` and `due` take the quick date syntax. Replies `todoWritten`.
    TodoAdd {
        text: String,
        group: Option<String>,
        status: Option<String>,
        scheduled: Option<String>,
        due: Option<String>,
        top: bool,
    },
    /// Set the status of a task. Replies `todoWritten`.
    TodoSetStatus {
        target: TodoRef,
        expect: ContentHash,
        status: String,
    },
    /// Set (or, with `none`, clear) the scheduled and due dates. Replies `todoWritten`.
    TodoSchedule {
        target: TodoRef,
        expect: ContentHash,
        scheduled: Option<String>,
        due: Option<String>,
    },
    /// Replace the text of a task. Replies `todoWritten`.
    TodoEdit {
        target: TodoRef,
        expect: ContentHash,
        text: String,
    },
    /// Delete a task with its continuation lines. Replies `todoWritten`.
    TodoDelete {
        target: TodoRef,
        expect: ContentHash,
    },
    /// Create `.notes.toml` with the commented default `[todo]` section. Never overwrites:
    /// an existing file is a conflict. Replies `todoWritten`.
    CreateNotesConfig,
    /// Put a deleted task back (the undo of `todoDelete`): inserts `block` before `line` if
    /// the file still has the hash `expect`, else after the task `afterId` (or at the end).
    /// Replies `todoWritten` with the line it landed on.
    TodoInsertAt {
        path: VaultPath,
        expect: ContentHash,
        line: u32,
        block: Vec<String>,
        after_id: Option<String>,
    },
    /// Move a task to another group (insert there, then delete here). A source that
    /// went stale is re-located by id; if that fails the task exists in both groups
    /// and the call fails with `duplicate`. Replies `todoWritten`.
    TodoMove {
        target: TodoRef,
        expect: ContentHash,
        group: String,
        top: bool,
    },
    /// Create a group file. Replies `todoWritten`.
    TodoGroupCreate { name: String },
    /// Rename a group: its file (links are fixed), then its heading. Replies `todoWritten`.
    TodoGroupRename {
        group: String,
        name: String,
        expect: Option<ContentHash>,
    },
    /// Delete an empty group (not the inbox). Replies `todoWritten`.
    TodoGroupDelete { group: String },
}

/// Where a bibliography result set came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CiteSource {
    /// Fetched from the running Zotero in this session.
    Zotero,
    /// The configured Better BibTeX auto-export file.
    Export,
    /// The cache of an earlier Zotero result.
    Cache,
}

/// One item in the vault's trash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TrashItem {
    /// Id for `restore` and `trashPurge`.
    pub id: String,
    /// Where the item was before it was deleted.
    pub path: String,
    /// When it was deleted (unix milliseconds).
    #[ts(type = "number")]
    pub at: u64,
    /// A folder rather than a note or file.
    pub is_dir: bool,
}

/// A bibliography entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CiteItem {
    pub citekey: String,
    pub title: String,
    /// Full names, "Given Family".
    pub authors: Vec<String>,
    /// "Smith", "Smith & Jones" or "Smith et al.".
    pub short_authors: String,
    pub year: Option<String>,
    /// Zotero item key, when known.
    pub key: Option<String>,
    /// Whether a PDF is known to exist; null when the source does not say.
    pub has_pdf: Option<bool>,
}

/// How a repository is committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum GitMode {
    /// Committed and pushed automatically after idle time.
    Backup,
    /// Never committed or pushed automatically.
    Shared,
}

/// How much YANTT metadata the app writes into a repository's notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum GitMetadata {
    /// Frontmatter of new notes, task ids, inline task fields.
    Full,
    /// Only what the user asks for.
    Minimal,
    /// No frontmatter or inline task fields at all.
    Off,
}

/// Where a repository comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum GitKind {
    Plain,
    Overleaf,
}

/// State of one path in a repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum GitFlag {
    Modified,
    Added,
    Deleted,
    Renamed,
    TypeChange,
    Conflicted,
    Untracked,
    Ignored,
}

/// What "Strip YANTT metadata" removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StripKinds {
    /// The frontmatter keys the app writes (`created`, `type`, `topics`); a block
    /// left empty goes too.
    pub frontmatter: bool,
    /// Task block ids (`^t-…`).
    pub ids: bool,
    /// Inline task fields (`[status:: …]`, `scheduled`, `due`, `done`).
    pub fields: bool,
}

/// One line of a strip preview: removed (`del`) or its replacement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StripLine {
    pub del: bool,
    /// 1-based line in the file as it is now (of the removed line, or the one replaced).
    pub line: u32,
    pub text: String,
}

/// A note a strip would change, with the hash its preview is based on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StripFile {
    pub path: VaultPath,
    pub expect: ContentHash,
    pub lines: Vec<StripLine>,
}

/// A note to strip, as previewed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct StripTarget {
    pub path: VaultPath,
    pub expect: ContentHash,
}

/// One changed path of a repository (relative to the repository).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GitFile {
    pub path: String,
    pub flag: GitFlag,
}

/// Status of one repository of the vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GitRepoState {
    /// Path relative to the vault root; empty for the vault root itself.
    pub root: String,
    pub mode: GitMode,
    pub kind: GitKind,
    pub branch: Option<String>,
    /// The branch it merges (`origin/main`), if it tracks one.
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<GitFile>,
    /// The folders a sparse clone checks out, as recorded in `.notes.toml`
    /// (`None`: everything).
    pub folders: Option<Vec<String>>,
    /// The metadata level in effect.
    pub metadata: GitMetadata,
    /// A git operation is running.
    pub busy: bool,
    /// The last failure (a failed pull, push, fetch or missing identity).
    pub error: Option<String>,
    /// Conflicted paths (relative to the repository) of the merge in progress.
    pub conflicts: Vec<String>,
    /// A merge is in progress (conflicts resolved or not, not yet committed).
    pub merging: bool,
}

/// A frontmatter value: a string or a list of strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
#[ts(export)]
pub enum MetaInput {
    Str(String),
    List(Vec<String>),
}

/// What [`Cmd::Complete`] completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CompleteKind {
    /// The target of a `[[wiki-link]]`.
    WikiLink,
}

/// One search hit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SearchHit {
    pub path: VaultPath,
    pub title: String,
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub type_: Option<String>,
    pub topics: Vec<String>,
    /// 1-based line of the first match, 0 if none.
    pub line: u32,
    pub snippet: String,
}

/// A heading of a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct HeadingItem {
    pub level: u8,
    pub text: String,
    /// 1-based line.
    pub line: u32,
}

/// A note as listed for quick-open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct NoteSummary {
    pub path: VaultPath,
    pub title: String,
    #[serde(rename = "type")]
    #[ts(rename = "type")]
    pub type_: Option<String>,
    pub topics: Vec<String>,
    /// Modification time, milliseconds since the Unix epoch.
    #[ts(type = "number")]
    pub mtime: i64,
    /// Hash of the file the entry was built from (use as `expect` of `setMeta`).
    pub hash: ContentHash,
    /// The day the note was created (`YYYY-MM-DD`): the `created:` of the
    /// frontmatter, else the day git first saw the file (then `created_estimated`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub created: Option<String>,
    /// `created` is not from the frontmatter but estimated from git history.
    #[serde(default)]
    pub created_estimated: bool,
}

/// A facet value and the number of notes that have it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FacetCount {
    pub name: String,
    pub count: u32,
}

/// A link to a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BacklinkItem {
    pub path: VaultPath,
    /// 1-based line of the link.
    pub line: u32,
    /// `[[wiki-link]]` (else an inline Markdown link).
    pub wiki: bool,
    /// Text of the line, trimmed to 120 characters.
    pub snippet: String,
}

/// A completion candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Candidate {
    /// Text to insert: the file stem, which always resolves.
    pub stem: String,
    pub title: String,
    pub path: VaultPath,
}

/// A user configuration file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ConfigFileKind {
    /// `config.toml`.
    Config,
    /// `keymap.toml`.
    Keymap,
    /// `user.css`.
    UserCss,
}

/// Where the output of a user command goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum OutputMode {
    /// Short output as a toast.
    #[default]
    Notify,
    /// A "Command output" panel.
    Buffer,
    /// A read-only terminal tab in the bottom panel (no PTY: the captured output
    /// is only displayed).
    Terminal,
}

/// Editor settings from `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EditorSettings {
    pub font_size: u16,
    pub line_width_ch: u16,
}

/// One keymap override; an empty `command` unbinds `key`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct KeyBind {
    pub key: String,
    pub command: String,
}

/// A theme in the theme list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ThemeSummary {
    pub id: String,
    pub title: String,
    /// `"light"` or `"dark"`.
    pub appearance: String,
    pub builtin: bool,
    /// CSS colours for a preview card: editor background and text, accent, heading, link, code background.
    pub swatches: Vec<String>,
}

/// A user command as the UI needs it (the program line stays in the core).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct UserCommandInfo {
    pub name: String,
    pub key: Option<String>,
    pub output: OutputMode,
}

/// The user configuration as sent to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigPayload {
    pub editor: EditorSettings,
    /// `theme` of config.toml.
    pub theme: Option<String>,
    /// `appearance.corners`: "rounded" or "square".
    pub corners: String,
    pub keymap: Vec<KeyBind>,
    pub user_css: Option<String>,
    pub themes: Vec<ThemeSummary>,
    pub commands: Vec<UserCommandInfo>,
    pub warnings: Vec<String>,
}

/// One directory entry.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DirEntry {
    pub path: VaultPath,
    pub name: String,
    pub is_dir: bool,
}

/// Unsaved text found in a journal when a note is opened.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Recovery {
    pub text: String,
    /// Disk hash the journaled text derived from.
    pub base: ContentHash,
    /// `base` equals the hash of the file now on disk.
    pub base_matches_disk: bool,
    /// Unix seconds when the text was journaled.
    #[ts(type = "number")]
    pub ts: u64,
}

/// A theme as sent to the UI.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ThemePayload {
    pub id: String,
    /// `"light"` or `"dark"`.
    pub appearance: String,
    pub css_vars: Vec<(String, String)>,
    /// Terminal colours, filled by the app from the theme crate.
    #[ts(type = "Record<string, string>")]
    pub xterm: serde_json::Value,
}

/// Replies to a [`Cmd`].
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum Reply {
    Startup {
        vault: Option<String>,
        theme: ThemePayload,
        /// The theme was chosen (`theme` in config.toml or a quick toggle), so it does not
        /// follow the system appearance.
        pinned: bool,
    },
    VaultOpened {
        root: String,
        created: Vec<String>,
    },
    Dir {
        entries: Vec<DirEntry>,
    },
    Opened {
        id: DocId,
        path: VaultPath,
        text: String,
        meta: DocMeta,
        hash: ContentHash,
        /// Journaled unsaved text of an earlier session that differs from the disk.
        recovery: Option<Recovery>,
        /// Text this note had when it was last closed or saved here, if the disk
        /// differs now (an external edit while the note was closed).
        seen_text: Option<String>,
        /// Origin of the change that made the disk differ from `seen_text`, if the
        /// app recorded one for exactly this disk content.
        seen_origin: Option<ChangeOrigin>,
    },
    Saved {
        id: DocId,
        #[ts(type = "number")]
        version: u64,
        hash: ContentHash,
    },
    /// The disk differs from `base`; nothing was written. `disk_text` is `None`
    /// if the disk content is not UTF-8.
    Conflict {
        id: DocId,
        disk: ContentHash,
        disk_text: Option<String>,
        /// Who or what wrote the disk content (`external` if the app did not see it).
        origin: ChangeOrigin,
    },
    /// The file is gone; save again with `force` to recreate it.
    Missing {
        id: DocId,
    },
    Theme {
        theme: ThemePayload,
    },
    Jobs {
        jobs: Vec<crate::JobInfo>,
    },
    JobStarted {
        id: u32,
    },
    PlotStatus {
        blocks: Vec<crate::PlotBlockInfo>,
    },
    PlotNeedsConfirm {
        confirm: crate::PlotConfirm,
    },
    BibExported {
        result: crate::BibExported,
    },
    ExportTargets {
        targets: crate::ExportTargets,
    },
    ImageSaved {
        path: VaultPath,
    },
    Dropped {
        items: Vec<crate::DropItem>,
    },
    Metrics {
        entries: Vec<(String, f64)>,
    },
    Config {
        config: ConfigPayload,
    },
    Themes {
        themes: Vec<ThemeSummary>,
    },
    /// The current layout (if one was saved) and the names of the named layouts.
    Layouts {
        #[ts(type = "unknown")]
        current: Option<serde_json::Value>,
        names: Vec<String>,
    },
    Layout {
        #[ts(type = "unknown")]
        layout: serde_json::Value,
    },
    /// Absolute path of a configuration file.
    Path {
        path: String,
    },
    SearchResults {
        hits: Vec<SearchHit>,
        /// Notes matching (those evaluated, if `partial`).
        #[ts(type = "number")]
        total: u64,
        /// The regex time cap was hit; matches may be missing.
        partial: bool,
        /// The index is still being built; `hits` is empty.
        indexing: bool,
    },
    Notes {
        notes: Vec<NoteSummary>,
        indexing: bool,
    },
    /// Result of `headings`.
    Headings {
        headings: Vec<HeadingItem>,
    },
    Facets {
        /// `type` values, most frequent first.
        types: Vec<FacetCount>,
        /// Topics, most frequent first.
        topics: Vec<FacetCount>,
        /// Notes under `inbox/`.
        inbox: u32,
        indexing: bool,
    },
    Backlinks {
        backlinks: Vec<BacklinkItem>,
        indexing: bool,
    },
    /// A rendered template; `cursor` is the byte offset of `{{cursor}}`.
    Template {
        text: String,
        cursor: Option<u32>,
    },
    /// Result of `setMeta`.
    Written {
        path: VaultPath,
        hash: ContentHash,
        /// `false` if the bytes did not change.
        changed: bool,
    },
    /// Result of `move`.
    Moved {
        from: VaultPath,
        to: VaultPath,
        /// Notes whose links were rewritten.
        updated: Vec<VaultPath>,
        /// Notes that could not be fixed, with the reason.
        skipped: Vec<String>,
    },
    /// Result of `moveDir`.
    FolderMoved {
        from: VaultPath,
        to: VaultPath,
        /// Files moved (notes and others).
        moved: u32,
        /// Notes whose links were rewritten.
        updated: u32,
        /// Files or links that could not be moved or fixed, with the reason.
        skipped: Vec<String>,
    },
    /// Result of `trash`: `trash` identifies the item for `restore`.
    Trashed {
        path: VaultPath,
        trash: String,
    },
    /// Result of `restore`.
    Restored {
        path: VaultPath,
    },
    /// Result of `trashList`.
    TrashItems {
        items: Vec<TrashItem>,
    },
    /// Result of `createNote`.
    Created {
        path: VaultPath,
        hash: ContentHash,
    },
    Candidates {
        items: Vec<Candidate>,
        indexing: bool,
    },
    /// Result of `citeSearch`.
    CiteResults {
        items: Vec<CiteItem>,
        source: CiteSource,
        /// The last attempt to reach Zotero failed.
        offline: bool,
        /// Zotero answers, but Better BibTeX is not installed or enabled.
        bbt_missing: bool,
    },
    /// Result of `getSettings`.
    Settings {
        settings: crate::SettingsSnapshot,
    },
    /// Result of `setSettings` and `writeConfigText`.
    SettingsWritten {
        result: crate::SettingsWritten,
    },
    /// Result of `readConfigText`.
    ConfigText {
        path: String,
        text: String,
        hash: ContentHash,
        exists: bool,
    },
    /// Result of `testZotero`.
    ConnectionTest {
        result: crate::ConnectionTest,
    },
    /// Result of `citeInfo`; `item` is null for an unknown key.
    CiteInfo {
        item: Option<CiteItem>,
        offline: bool,
        bbt_missing: bool,
    },
    /// Result of `citeLiteratureNote`: the note to open; `created` is false if it existed.
    LiteratureNote {
        path: VaultPath,
        created: bool,
    },
    /// Result of `changedNotes`.
    ChangedNotes {
        notes: Vec<ChangedNote>,
        indexing: bool,
    },
    /// The `claude` program that would start: its absolute path (none when it is not
    /// installed), the notes folder it would start in, and whether the user confirmed this path.
    ClaudeInfo {
        path: Option<String>,
        folder: String,
        confirmed: bool,
    },
    /// Result of the git commands and `gitStatus`.
    GitStatus {
        repos: Vec<GitRepoState>,
    },
    /// Result of `stripPreview`.
    StripPreview {
        files: Vec<StripFile>,
        /// Notes that cannot be stripped (e.g. invalid frontmatter), with the reason.
        skipped: Vec<String>,
        /// Task ids kept because a link or embed points at them, with the notes.
        kept: Vec<String>,
    },
    /// Result of `stripApply`: what was written, what was skipped and why.
    StripApplied {
        written: Vec<VaultPath>,
        skipped: Vec<String>,
    },
    /// Result of `overleafFolder`: `overleaf/<slug>`, `None` if the name has no
    /// letter or digit.
    OverleafFolder {
        folder: Option<String>,
    },
    /// Result of `repoFolders`.
    RepoFolders {
        folders: Vec<String>,
        selected: Option<Vec<String>>,
    },
    /// The save was put in a queue because a git operation holds the repository; the
    /// text is journaled and is written when the operation ends (`saveReplayed`).
    SaveQueued {
        id: DocId,
        #[ts(type = "number")]
        version: u64,
    },
    /// Result of `todoList`.
    Todos {
        items: Vec<TodoItem>,
        /// Local date the Today flags were computed for.
        today: String,
        indexing: bool,
    },
    /// Result of `todoGroups`.
    TodoGroups {
        groups: Vec<TodoGroup>,
        settings: TodoSettings,
        today: String,
        indexing: bool,
    },
    /// Result of `todoParseDate`.
    TodoDate {
        date: Option<String>,
        today: String,
    },
    /// Result of the task and group writes.
    TodoWritten {
        write: TodoWrite,
    },
    /// Result of `trayStatus`.
    TrayStatus {
        hide_on_close: bool,
    },
    /// Result of `takeTrayCommands`: palette command ids, oldest first.
    TrayCommands {
        ids: Vec<String>,
    },
    Ok,
}

/// Where a change of a file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum OriginKind {
    /// An operation of the `yantt` CLI through the app's socket.
    Socket,
    /// Any other process writing the file (the default; never attributed).
    External,
    /// A git operation of the app (set by the git integration).
    Git,
    /// The user reloaded the note from disk.
    Reload,
    /// The user's own action in the app (triage, rename, capture): never marked.
    Local,
}

/// Provenance of a change (D38).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChangeOrigin {
    pub kind: OriginKind,
    /// The `yantt` operation (`replace`, `append-section`, ...) for `socket`.
    pub op: Option<String>,
    /// Name the caller gave (`--as`, `YANTT_CLIENT`) or its parent process name.
    pub client: Option<String>,
    /// Unix milliseconds.
    #[ts(type = "number")]
    pub at: u64,
}

impl ChangeOrigin {
    /// An unattributed change at `at` (Unix ms).
    pub fn external(at: u64) -> Self {
        Self {
            kind: OriginKind::External,
            op: None,
            client: None,
            at,
        }
    }
}

/// A closed note that changed since the user last saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ChangedNote {
    pub path: VaultPath,
    pub origin: ChangeOrigin,
    /// Unix milliseconds of the change (the origin's time, else the file's mtime).
    #[ts(type = "number")]
    pub at: u64,
    /// 1-based first line that differs from the seen text.
    pub line: u32,
    /// That line as it is now, trimmed to 120 characters (empty if it was deleted).
    pub snippet: String,
}

/// Events pushed from the core to the UI.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[ts(export)]
pub enum CoreEvent {
    ThemeChanged {
        theme: ThemePayload,
    },
    /// A `repoPrepare` job is done: the clone waits in a staging folder (`prepare`
    /// is its id for `repoFinish` and `repoDiscard`) and these are its top-level
    /// folders. `warning` is shown to the user (a token stored as plain text).
    RepoPrepared {
        job: u32,
        prepare: String,
        folders: Vec<String>,
        warning: Option<String>,
    },
    /// A `repoFinish` job is done: the repository is in the vault at `path`.
    RepoAdded {
        job: u32,
        path: String,
    },
    /// The nested repository `from` is now at `to` (vault-relative); open notes
    /// in it got `docMoved` already.
    RepoMoved {
        from: String,
        to: String,
    },
    Toast {
        message: String,
    },
    /// The file of an open document changed on disk. `text` is `None` if it is not UTF-8.
    DocChanged {
        id: DocId,
        hash: ContentHash,
        text: Option<String>,
        /// Who or what changed the file (never guessed: unknown is `external`).
        origin: ChangeOrigin,
    },
    /// The file of an open document is gone.
    DocMissing {
        id: DocId,
    },
    /// The file of an open document was renamed or moved.
    DocMoved {
        id: DocId,
        path: VaultPath,
    },
    /// The listing of a directory may have changed on disk (`None`: the vault
    /// root). Debounced: at most once per directory and watcher batch.
    DirChanged {
        dir: Option<VaultPath>,
    },
    /// The user configuration was reloaded.
    ConfigChanged {
        config: ConfigPayload,
    },
    /// The index changed (debounced to one event per 200 ms at most); lenses and
    /// backlinks should refresh. Also sent when the first build finishes.
    IndexChanged {
        #[ts(type = "number")]
        generation: u64,
    },
    /// An agent asked for the active note (`yantt context`): answer within 2 s
    /// with `contextReply`.
    ContextRequest {
        #[ts(type = "number")]
        id: u64,
    },
    /// Status of all repositories of the vault changed.
    GitStatus {
        repos: Vec<GitRepoState>,
    },
    /// A git operation is about to run in repo `root`: save the dirty documents
    /// under it and answer with `gitFlushDone { id }` (within 5 s, else the operation
    /// is abandoned).
    GitFlushRequest {
        root: String,
        #[ts(type = "number")]
        id: u64,
    },
    /// A save that was queued during a git operation was executed. `hash` is set
    /// if it was written; otherwise `outcome` says why not (the text stays journaled).
    SaveReplayed {
        id: DocId,
        #[ts(type = "number")]
        version: u64,
        outcome: ReplayOutcome,
        hash: Option<ContentHash>,
    },
    /// A user command ended. `status` is `None` if it was killed (timeout) or
    /// did not exit normally.
    CommandFinished {
        name: String,
        status: Option<i32>,
        output: String,
        output_mode: OutputMode,
    },
    /// Lint findings of the text saved as `version` of document `doc` (sent after
    /// a save; the UI drops it if the editor has moved on to another version).
    Diagnostics {
        doc: DocId,
        #[ts(type = "number")]
        version: u64,
        items: Vec<crate::lint::DiagItem>,
    },
    /// A background job changed state.
    Job {
        job: crate::JobInfo,
    },
    /// Plot outputs of `note` changed (refresh the stale badges).
    PlotsChanged {
        note: VaultPath,
    },
    /// The process of a terminal ended (`code` is `None` if it was killed by a
    /// signal). All of its output has been sent on the terminal's channel before.
    TermExited {
        id: u32,
        code: Option<i32>,
    },
    /// Whether closing the window now hides it to the tray (a tray icon is
    /// shown and `tray.close_to_tray` is on) changed.
    TrayChanged {
        hide_on_close: bool,
    },
    /// The session is ending (SIGTERM, SIGHUP): flush every open note exactly as
    /// the close button does, then answer with `flushDone { id }` (within `session::FLUSH_TIMEOUT` of the app).
    FlushRequested {
        #[ts(type = "number")]
        id: u64,
    },
    /// The tray menu chose commands: fetch them with `takeTrayCommands` and run them.
    TrayCommands,
    /// "Quit" in the tray menu: close the window the way the close button does
    /// when there is no tray (flush, unsaved-changes dialog, exit).
    QuitRequested,
}

/// What became of a save queued during a git operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum ReplayOutcome {
    Saved,
    /// The file changed meanwhile; nothing was written.
    Conflict,
    Missing,
    Failed,
}

/// Error reported to the UI.
#[derive(Debug, Clone, Serialize, Deserialize, TS, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
#[error("{kind:?}: {message}")]
pub struct UiError {
    pub kind: UiErrorKind,
    pub message: String,
}

/// Category of a [`UiError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum UiErrorKind {
    NotFound,
    NotUtf8,
    InvalidPath,
    Io,
    StaleVersion,
    NoVault,
    Clipboard,
    /// A user command could not be parsed or started.
    Command,
    /// The index is still being built ("indexing...").
    Busy,
    /// git needs `user.name` / `user.email`; the message says how to set them.
    Identity,
    /// A git command failed.
    Git,
    /// A moved task is now in both groups; the message names the group.
    Duplicate,
    Internal,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Eol, detect};
    use serde_json::json;

    #[test]
    fn cmd_save_shape() {
        let c = Cmd::Save {
            id: DocId(1),
            version: 3,
            base: ContentHash::of(b"b"),
            force: false,
            text: "x".into(),
        };
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(
            v,
            json!({"type":"save","data":{"id":1,"version":3,"base":ContentHash::of(b"b"),"force":false,"text":"x"}})
        );
        let back: Cmd = serde_json::from_value(v).unwrap();
        assert!(matches!(
            back,
            Cmd::Save {
                force: false,
                version: 3,
                ..
            }
        ));
    }

    #[test]
    fn reply_conflict_and_missing_shape() {
        let h = ContentHash::of(b"d");
        let r = Reply::Conflict {
            id: DocId(2),
            disk: h,
            disk_text: None,
            origin: ChangeOrigin::external(0),
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["data"]["origin"]["kind"], "external");
        assert_eq!(v["type"], "conflict");
        assert_eq!(v["data"]["diskText"], serde_json::Value::Null);
        assert!(matches!(
            serde_json::from_value::<Reply>(v).unwrap(),
            Reply::Conflict {
                disk_text: None,
                ..
            }
        ));
        let m = serde_json::to_value(Reply::Missing { id: DocId(2) }).unwrap();
        assert_eq!(m, json!({"type":"missing","data":{"id":2}}));
    }

    #[test]
    fn doc_events_round_trip() {
        let h = ContentHash::of(b"d");
        let e = CoreEvent::DocChanged {
            id: DocId(1),
            hash: h,
            text: Some("t".into()),
            origin: ChangeOrigin::external(5),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["type"], "docChanged");
        assert_eq!(v["data"]["origin"]["kind"], "external");
        assert_eq!(v["data"]["origin"]["client"], serde_json::Value::Null);
        assert_eq!(v["data"]["text"], "t");
        assert!(matches!(
            serde_json::from_value::<CoreEvent>(v).unwrap(),
            CoreEvent::DocChanged { text: Some(_), .. }
        ));
        let e = CoreEvent::DocMissing { id: DocId(1) };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"docMissing","data":{"id":1}})
        );
        let e = CoreEvent::DirChanged { dir: None };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"dirChanged","data":{"dir":null}})
        );
        let e = CoreEvent::DocMoved {
            id: DocId(1),
            path: VaultPath::from_rel("a/b.md").unwrap(),
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["type"], "docMoved");
        assert!(matches!(
            serde_json::from_value::<CoreEvent>(v).unwrap(),
            CoreEvent::DocMoved { .. }
        ));
    }

    #[test]
    fn command_finished_shape() {
        let e = CoreEvent::CommandFinished {
            name: "n".into(),
            status: Some(0),
            output: "o".into(),
            output_mode: OutputMode::Buffer,
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type":"commandFinished","data":{"name":"n","status":0,"output":"o","outputMode":"buffer"}})
        );
        let c: Cmd = serde_json::from_value(
            json!({"type":"runUserCommand","data":{"name":"n","file":null,"selection":"s"}}),
        )
        .unwrap();
        assert!(matches!(
            c,
            Cmd::RunUserCommand {
                selection: Some(_),
                ..
            }
        ));
        let c: Cmd =
            serde_json::from_value(json!({"type":"openConfigFile","data":{"which":"userCss"}}))
                .unwrap();
        assert!(matches!(
            c,
            Cmd::OpenConfigFile {
                which: ConfigFileKind::UserCss
            }
        ));
    }

    #[test]
    fn cmd_unit_shape() {
        assert_eq!(
            serde_json::to_value(Cmd::GetStartup).unwrap(),
            json!({"type":"getStartup"})
        );
        let c: Cmd = serde_json::from_value(json!({"type":"getStartup"})).unwrap();
        assert!(matches!(c, Cmd::GetStartup));
    }

    #[test]
    fn reply_opened_round_trip() {
        let r = Reply::Opened {
            id: DocId(7),
            path: VaultPath::from_rel("a/b.md").unwrap(),
            text: "hi".into(),
            meta: detect(b"hi\n"),
            hash: ContentHash::of(b"hi\n"),
            recovery: None,
            seen_text: None,
            seen_origin: None,
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["type"], "opened");
        assert_eq!(v["data"]["meta"]["finalNewline"], true);
        assert_eq!(v["data"]["recovery"], serde_json::Value::Null);
        assert_eq!(v["data"]["seenText"], serde_json::Value::Null);
        let back: Reply = serde_json::from_value(v).unwrap();
        match back {
            Reply::Opened { id, meta, .. } => {
                assert_eq!(id, DocId(7));
                assert_eq!(meta.eol, Eol::Lf);
            }
            _ => panic!("wrong variant"),
        }
    }

    #[test]
    fn journal_cmds_and_recovery_shape() {
        let h = ContentHash::of(b"b");
        let c = Cmd::Journal {
            id: DocId(4),
            base: h,
            text: "t".into(),
            version: 7,
        };
        assert_eq!(
            serde_json::to_value(&c).unwrap(),
            json!({"type":"journal","data":{"id":4,"base":h,"text":"t","version":7}})
        );
        let c: Cmd =
            serde_json::from_value(json!({"type":"discardRecovery","data":{"path":"a/b.md"}}))
                .unwrap();
        assert!(matches!(c, Cmd::DiscardRecovery { .. }));
        let r = Reply::Opened {
            id: DocId(1),
            path: VaultPath::from_rel("a.md").unwrap(),
            text: String::new(),
            meta: detect(b""),
            hash: h,
            recovery: Some(Recovery {
                text: "r".into(),
                base: h,
                base_matches_disk: true,
                ts: 9,
            }),
            seen_text: Some("s".into()),
            seen_origin: None,
        };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["data"]["seenText"], "s");
        assert_eq!(v["data"]["recovery"]["baseMatchesDisk"], true);
        assert_eq!(v["data"]["recovery"]["ts"], 9);
        assert_eq!(v["data"]["recovery"]["text"], "r");
        assert!(matches!(
            serde_json::from_value::<Reply>(v).unwrap(),
            Reply::Opened {
                recovery: Some(_),
                seen_text: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn index_cmds_and_events_shape() {
        let c: Cmd =
            serde_json::from_value(json!({"type":"search","data":{"query":"a","limit":5}}))
                .unwrap();
        assert!(matches!(c, Cmd::Search { limit: 5, .. }));
        let c: Cmd = serde_json::from_value(json!({
            "type":"capture","data":{"title":"t","type":"idea","topics":[],"body":null}
        }))
        .unwrap();
        assert!(matches!(c, Cmd::Capture { type_: Some(_), .. }));
        let c: Cmd = serde_json::from_value(json!({
            "type":"complete","data":{"kind":"wikiLink","prefix":"x"}
        }))
        .unwrap();
        assert!(matches!(c, Cmd::Complete { .. }));
        let c: Cmd = serde_json::from_value(json!({
            "type":"contextReply","data":{"id":3,"path":null,"selection":"s","cursorLine":4}
        }))
        .unwrap();
        assert!(matches!(
            c,
            Cmd::ContextReply {
                id: 3,
                cursor_line: Some(4),
                ..
            }
        ));
        let r = Reply::SearchResults {
            hits: vec![SearchHit {
                path: VaultPath::from_rel("a.md").unwrap(),
                title: "A".into(),
                type_: Some("idea".into()),
                topics: vec![],
                line: 2,
                snippet: "s".into(),
            }],
            total: 1,
            partial: false,
            indexing: false,
        };
        let v = serde_json::to_value(r).unwrap();
        assert_eq!(v["type"], "searchResults");
        assert_eq!(v["data"]["hits"][0]["type"], "idea");
        assert_eq!(v["data"]["indexing"], false);
        assert_eq!(
            serde_json::to_value(CoreEvent::IndexChanged { generation: 2 }).unwrap(),
            json!({"type":"indexChanged","data":{"generation":2}})
        );
        assert_eq!(
            serde_json::to_value(CoreEvent::ContextRequest { id: 1 }).unwrap(),
            json!({"type":"contextRequest","data":{"id":1}})
        );
    }

    #[test]
    fn ui_error_json() {
        let e = UiError {
            kind: UiErrorKind::NotUtf8,
            message: "bad".into(),
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"kind":"notUtf8","message":"bad"})
        );
        assert_eq!(e.to_string(), "NotUtf8: bad");
    }
}
