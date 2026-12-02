//! Agent operations over the notes folder: pure functions over a [`Vault`] and an
//! [`Index`], with serde request and response types (`PROTO` 1).
//!
//! Every write is a compare-and-swap on the hash of the whole file
//! ([`Vault::write_path`]): a stale hash is refused with the current one and nothing
//! is written. Writes never go through an open editor document, so the watcher
//! reports them as external changes.

mod capture;
mod clock;
mod doc;
mod edit;
mod error;
pub mod git;
mod meta;
mod mv;
pub mod policy;
mod read;
mod strip;
mod todo;
pub mod wire;

pub use clock::{Civil, now_local, now_utc};
pub use error::OpsError;
pub use meta::MetaValue;
pub use policy::Policy;
pub use yantt_config::notes::Metadata;
pub use yantt_core_types::{TodoGroup, TodoItem, TodoQuery, TodoRef, TodoSettings, TodoWrite};

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use yantt_core_types::{ContentHash, VaultPath};
use yantt_index::Index;
use yantt_vault::fs::Fs;
use yantt_vault::settle::{RealSleeper, Settled, settle};
use yantt_vault::{Vault, WriteOutcome};

/// Protocol version of [`Request`] and [`Response`].
pub const PROTO: u32 = 1;
/// Highest protocol version spoken. Version 2 only adds the optional `client` of the
/// hello (provenance of changes); requests and responses are those of version 1.
pub const PROTO_MAX: u32 = 2;

/// Everything an operation needs.
pub struct OpsCtx<'a, F: Fs> {
    /// The notes folder (only `&self` methods are used; open documents are untouched).
    pub vault: &'a Vault<F>,
    /// The index of the same folder.
    pub index: &'a Index,
    policy: Policy,
    now: Box<dyn Fn() -> Civil + Send + Sync>,
    settle_hook: Option<&'a (dyn Fn(&Path) + Sync)>,
    todo_hook: Option<&'a (dyn Fn(&str) + Sync)>,
}

impl<'a, F: Fs> OpsCtx<'a, F> {
    /// A context using local time for templates and capture file names, and the
    /// metadata levels of the vault's `.notes.toml` as it is now.
    pub fn new(vault: &'a Vault<F>, index: &'a Index) -> Self {
        Self {
            vault,
            index,
            policy: Policy::load(vault.root()),
            now: Box::new(now_local),
            settle_hook: None,
            todo_hook: None,
        }
    }

    /// Calls `hook` with each displaced file just before it is settled (tests use it
    /// to make a displaced file differ so that it is kept).
    pub fn with_settle_hook(mut self, hook: &'a (dyn Fn(&Path) + Sync)) -> Self {
        self.settle_hook = Some(hook);
        self
    }

    /// Replaces the metadata levels read from `.notes.toml`.
    pub fn with_policy(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }

    /// The metadata level for `path` (see [`Policy::for_path`]).
    pub fn metadata(&self, path: &VaultPath) -> Metadata {
        self.policy.for_path(path)
    }

    /// Replaces the clock used for `{{date}}` and friends (e.g. with a fixed time in tests).
    pub fn with_clock(mut self, now: impl Fn() -> Civil + Send + Sync + 'static) -> Self {
        self.now = Box::new(now);
        self
    }

    /// Calls `hook` with the name of a step of a multi-file task operation (`move:
    /// inserted`, just before the source is edited), so tests can interleave a writer.
    pub fn with_todo_hook(mut self, hook: &'a (dyn Fn(&str) + Sync)) -> Self {
        self.todo_hook = Some(hook);
        self
    }
}

/// One operation request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Search the index.
    Search {
        /// Query string (see the index query syntax).
        query: String,
        /// Maximum hits (default 20).
        #[serde(default)]
        limit: Option<usize>,
    },
    /// Headings of a note.
    Outline {
        /// Note.
        path: VaultPath,
    },
    /// Read a note, a section or a line range.
    Get {
        /// `path`, `path#heading` (slug or text, case-insensitive) or `path:a-b`
        /// (1-based inclusive lines).
        target: String,
    },
    /// Replace a line range or the whole file.
    Replace {
        /// Note.
        path: VaultPath,
        /// Hash of the whole file the edit is based on.
        expect: ContentHash,
        /// First line to replace (1-based); both lines or neither.
        #[serde(default)]
        from_line: Option<u32>,
        /// Last line to replace (inclusive).
        #[serde(default)]
        to_line: Option<u32>,
        /// New text.
        text: String,
    },
    /// Append text to the end of a heading's section.
    AppendSection {
        /// Note.
        path: VaultPath,
        /// Hash of the whole file the edit is based on.
        expect: ContentHash,
        /// Heading text or slug; `## Text` also sets the level of a new heading.
        heading: String,
        /// Text to add.
        text: String,
    },
    /// What stripping the app's metadata would change in the notes under `scope`
    /// (`""`: all); writes nothing.
    StripPreview {
        /// Folder, vault-relative.
        scope: String,
        /// What to remove.
        kinds: yantt_core_types::StripKinds,
    },
    /// Strips the app's metadata from one note, if it is still `expect`.
    StripFile {
        /// Note.
        path: VaultPath,
        /// Hash the preview was made from.
        expect: ContentHash,
        /// What to remove.
        kinds: yantt_core_types::StripKinds,
    },
    /// Set, replace or delete one frontmatter key.
    SetMeta {
        /// Note.
        path: VaultPath,
        /// Hash of the whole file the edit is based on.
        expect: ContentHash,
        /// Top-level key.
        key: String,
        /// New value; `null` or absent deletes the key.
        #[serde(default)]
        value: Option<MetaValue>,
    },
    /// Rename a note and fix the links to it.
    Move {
        /// Current path.
        from: VaultPath,
        /// New path (must not exist).
        to: VaultPath,
        /// Hash the note must have.
        #[serde(default)]
        expect: Option<ContentHash>,
    },
    /// Notes linking to a note.
    Backlinks {
        /// Note.
        path: VaultPath,
    },
    /// Create an inbox note from a template.
    Capture {
        /// Title.
        title: String,
        /// Frontmatter `type` (also selects `templates/<type>.md` if it exists).
        #[serde(default, rename = "type")]
        type_: Option<String>,
        /// Frontmatter `topics`.
        #[serde(default)]
        topics: Option<Vec<String>>,
        /// Body text, put at the template's cursor or appended.
        #[serde(default)]
        body: Option<String>,
    },
    /// Create a note at `path` from a template (the path must not exist).
    Create {
        /// New note.
        path: VaultPath,
        /// Name of `templates/<name>.md` (default `note`).
        #[serde(default)]
        template: Option<String>,
        /// Value of `{{title}}` (default: the file stem).
        #[serde(default)]
        title: Option<String>,
    },
    /// Render a template.
    Template {
        /// Name of `templates/<name>.md`.
        name: String,
        /// Value of `{{title}}`.
        #[serde(default)]
        title: Option<String>,
    },
    /// Tasks matching a query (from the index).
    TodoList {
        /// Selection.
        #[serde(default)]
        query: TodoQuery,
    },
    /// Groups, statuses and today's date.
    TodoGroups,
    /// Read a date as typed (`fri`, `+3d`, `12-03`).
    TodoParseDate {
        /// The text.
        input: String,
    },
    /// Append a task to a group (compare-and-swap with retries; no `expect`).
    TodoAdd {
        /// Text of the task.
        text: String,
        /// Group id (default group when absent).
        #[serde(default)]
        group: Option<String>,
        /// Status name.
        #[serde(default)]
        status: Option<String>,
        /// Scheduled date (quick syntax).
        #[serde(default)]
        scheduled: Option<String>,
        /// Due date (quick syntax).
        #[serde(default)]
        due: Option<String>,
        /// Insert before the first task instead of at the end.
        #[serde(default)]
        top: bool,
    },
    /// Set the status of a task.
    TodoSetStatus {
        /// The task.
        target: TodoRef,
        /// Hash of the whole group file.
        expect: ContentHash,
        /// Status name.
        status: String,
    },
    /// Set the first status of category `done` (nothing to do if the task is done).
    TodoDone {
        /// The task.
        target: TodoRef,
        /// Hash of the whole group file.
        expect: ContentHash,
    },
    /// Set or (with `none`) clear the scheduled and due dates.
    TodoSchedule {
        /// The task.
        target: TodoRef,
        /// Hash of the whole group file.
        expect: ContentHash,
        /// Scheduled date (quick syntax), `none` clears, absent keeps.
        #[serde(default)]
        scheduled: Option<String>,
        /// Due date (quick syntax), `none` clears, absent keeps.
        #[serde(default)]
        due: Option<String>,
    },
    /// Replace the text of a task.
    TodoEdit {
        /// The task.
        target: TodoRef,
        /// Hash of the whole group file.
        expect: ContentHash,
        /// New text.
        text: String,
    },
    /// Delete a task and its continuation lines.
    TodoDelete {
        /// The task.
        target: TodoRef,
        /// Hash of the whole group file.
        expect: ContentHash,
    },
    /// Create `.notes.toml` with the commented default sections (compare-and-swap create,
    /// never overwrites).
    CreateNotesConfig,
    /// Put a deleted task back: insert `block` before `line` if the file still has the
    /// hash `expect`, else after the task `after_id` (or at the end).
    TodoInsertAt {
        /// Group file.
        path: yantt_core_types::VaultPath,
        /// Hash of the group file after the delete.
        expect: ContentHash,
        /// 1-based line the block was removed from.
        line: u32,
        /// The lines to insert, without terminators.
        block: Vec<String>,
        /// Closest task above the removed one.
        after_id: Option<String>,
    },
    /// Move a task to another group (insert there, then delete here).
    TodoMove {
        /// The task.
        target: TodoRef,
        /// Hash of the source group file.
        expect: ContentHash,
        /// Target group id.
        group: String,
        /// Insert before the first task instead of at the end.
        #[serde(default)]
        top: bool,
    },
    /// Create a group file.
    TodoGroupCreate {
        /// Display name (the file name is derived from it).
        name: String,
    },
    /// Rename a group: its file, then its heading.
    TodoGroupRename {
        /// Group id.
        group: String,
        /// New display name.
        name: String,
        /// Hash the group file must have.
        #[serde(default)]
        expect: Option<ContentHash>,
    },
    /// Delete an empty group (not the default group).
    TodoGroupDelete {
        /// Group id.
        group: String,
    },
    /// Status of the vault's git repositories.
    GitStatus,
    /// Commit all changes of a repository (completes a merge in progress).
    GitCommit {
        /// Repository, relative to the vault (absent: the only repository).
        #[serde(default)]
        repo: Option<String>,
        /// Commit message.
        message: String,
    },
    /// Fetch and merge the upstream.
    GitPull {
        /// Repository (absent: the only repository).
        #[serde(default)]
        repo: Option<String>,
    },
    /// Push the current branch (never forced).
    GitPush {
        /// Repository (absent: the only repository).
        #[serde(default)]
        repo: Option<String>,
    },
    /// Clone an Overleaf project into `overleaf/<name>` (shared repository).
    OverleafAdd {
        /// `https://git.overleaf.com/<project id>`.
        url: String,
        /// Directory name (default: the project id).
        #[serde(default)]
        name: Option<String>,
        /// Overleaf git authentication token.
        token: yantt_core_types::Secret,
    },
    /// Pull, commit all changes of an Overleaf repository and push.
    OverleafPush {
        /// Repository (absent: the only Overleaf repository).
        #[serde(default)]
        repo: Option<String>,
        /// Commit message.
        message: String,
    },
}

impl Request {
    /// Whether this is one of the task operations.
    pub fn is_todo(&self) -> bool {
        matches!(
            self,
            Self::TodoList { .. }
                | Self::TodoGroups
                | Self::TodoParseDate { .. }
                | Self::TodoAdd { .. }
                | Self::TodoSetStatus { .. }
                | Self::TodoDone { .. }
                | Self::TodoSchedule { .. }
                | Self::TodoEdit { .. }
                | Self::TodoDelete { .. }
                | Self::CreateNotesConfig
                | Self::TodoInsertAt { .. }
                | Self::TodoMove { .. }
                | Self::TodoGroupCreate { .. }
                | Self::TodoGroupRename { .. }
                | Self::TodoGroupDelete { .. }
        )
    }

    /// Whether this is one of the git operations (they need no index).
    pub fn is_git(&self) -> bool {
        matches!(
            self,
            Self::GitStatus
                | Self::GitCommit { .. }
                | Self::GitPull { .. }
                | Self::GitPush { .. }
                | Self::OverleafAdd { .. }
                | Self::OverleafPush { .. }
        )
    }
}

/// A search hit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HitInfo {
    /// Note.
    pub path: VaultPath,
    /// Title.
    pub title: String,
    /// Frontmatter type.
    #[serde(rename = "type")]
    pub type_: Option<String>,
    /// Frontmatter topics.
    pub topics: Vec<String>,
    /// 1-based line of the first match, 0 if none.
    pub line: u32,
    /// Context of the match.
    pub snippet: String,
}

/// A heading.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadingInfo {
    /// 1-6.
    pub level: u8,
    /// Text as written.
    pub text: String,
    /// Anchor.
    pub slug: String,
    /// First line (1-based).
    pub from_line: u32,
    /// Last line of the section (1-based, inclusive).
    pub to_line: u32,
}

/// Kind of a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// `[[wiki-link]]`.
    Wiki,
    /// `[text](relative.md)`.
    Link,
}

/// One link to a note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BacklinkInfo {
    /// Linking note.
    pub path: VaultPath,
    /// 1-based line.
    pub line: u32,
    /// Link kind.
    pub kind: LinkKind,
    /// Text of the line, trimmed and cut to 120 characters.
    #[serde(default)]
    pub snippet: String,
}

/// The old and new path of a moved note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    /// Old path.
    pub from: VaultPath,
    /// New path.
    pub to: VaultPath,
}

/// A note whose links could not be fixed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    /// The note.
    pub path: VaultPath,
    /// Why.
    pub reason: String,
}

/// One operation response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Response {
    /// Result of `search`.
    Search {
        /// Best hits.
        hits: Vec<HitInfo>,
        /// Number of matching notes.
        total: usize,
        /// The search hit its time cap.
        partial: bool,
    },
    /// Result of `outline`.
    Outline {
        /// Hash of the file.
        hash: ContentHash,
        /// Headings in document order.
        headings: Vec<HeadingInfo>,
    },
    /// Result of `get`.
    Get {
        /// Hash of the whole file (use as `expect`).
        hash: ContentHash,
        /// The text, with `\n` line endings, without BOM.
        text: String,
        /// First line returned (1-based).
        from_line: u32,
        /// Last line returned.
        to_line: u32,
    },
    /// Result of `replace`, `append_section` and `set_meta`.
    Written {
        /// Note.
        path: VaultPath,
        /// Hash of the file now.
        hash: ContentHash,
        /// `false` if the edit left the bytes unchanged (nothing written).
        changed: bool,
    },
    /// Result of `strip_preview`.
    StripPreview {
        /// Notes that would change.
        files: Vec<yantt_core_types::StripFile>,
        /// Notes that cannot be stripped, with the reason.
        skipped: Vec<String>,
        /// Task ids left in place because something links to them, with why.
        kept: Vec<String>,
    },
    /// Result of `move`.
    Move {
        /// What moved.
        moved: Moved,
        /// Notes whose links were rewritten.
        updated: Vec<VaultPath>,
        /// Notes that could not be fixed.
        skipped: Vec<Skipped>,
    },
    /// Result of `backlinks`.
    Backlinks {
        /// Links to the note.
        backlinks: Vec<BacklinkInfo>,
    },
    /// Result of `capture`.
    Capture {
        /// The new note.
        path: VaultPath,
        /// Hash of the new file.
        hash: ContentHash,
    },
    /// Result of `template`.
    Template {
        /// Rendered text.
        text: String,
        /// Byte offset of `{{cursor}}` in `text`, if the template has one.
        cursor: Option<usize>,
    },
    /// Result of `todo_list`.
    TodoItems {
        /// Tasks.
        items: Vec<TodoItem>,
        /// Local date (`YYYY-MM-DD`) the Today flags were computed for.
        today: String,
    },
    /// Result of `todo_groups`.
    TodoGroups {
        /// Groups, default group first.
        groups: Vec<TodoGroup>,
        /// Statuses and settings from `.notes.toml`.
        settings: TodoSettings,
        /// Local date.
        today: String,
    },
    /// Result of `todo_parse_date`.
    TodoDate {
        /// The date, `None` if the text cannot be read.
        date: Option<String>,
        /// Local date.
        today: String,
    },
    /// Result of the task and group writes.
    TodoWritten {
        /// What was written.
        write: TodoWrite,
    },
    /// Result of the git operations: the repositories after the operation.
    Git {
        /// What happened (empty for `git_status`).
        message: String,
        /// State of every repository.
        repos: Vec<yantt_core_types::GitRepoState>,
    },
}

/// Runs one request.
pub fn handle<F: Fs>(ctx: &OpsCtx<'_, F>, req: Request) -> Result<Response, OpsError> {
    match req {
        Request::Search { query, limit } => read::search(ctx, &query, limit.unwrap_or(20)),
        Request::Outline { path } => read::outline(ctx, &path),
        Request::Get { target } => read::get(ctx, &target),
        Request::Replace {
            path,
            expect,
            from_line,
            to_line,
            text,
        } => edit::replace(ctx, &path, expect, from_line, to_line, &text),
        Request::AppendSection {
            path,
            expect,
            heading,
            text,
        } => edit::append_section(ctx, &path, expect, &heading, &text),
        Request::SetMeta {
            path,
            expect,
            key,
            value,
        } => meta::set_meta(ctx, &path, expect, &key, value.as_ref()),
        Request::Move { from, to, expect } => mv::move_note(ctx, &from, &to, expect),
        Request::StripPreview { scope, kinds } => strip::preview(ctx, &scope, kinds),
        Request::StripFile {
            path,
            expect,
            kinds,
        } => strip::strip_file(ctx, &path, expect, kinds),
        Request::Backlinks { path } => read::backlinks(ctx, &path),
        Request::Capture {
            title,
            type_,
            topics,
            body,
        } => capture::capture(
            ctx,
            &title,
            type_.as_deref(),
            topics.as_deref(),
            body.as_deref(),
        ),
        Request::Create {
            path,
            template,
            title,
        } => capture::create(ctx, &path, template.as_deref(), title.as_deref()),
        Request::Template { name, title } => capture::template(ctx, &name, title.as_deref()),
        r if r.is_todo() => todo::handle(ctx, r),
        git_req => git::direct(ctx.vault.root(), git_req),
    }
}

/// Displaced files of the writes of one operation, to be settled at its end.
#[derive(Default)]
pub(crate) struct Writes {
    displaced: Vec<(PathBuf, Option<ContentHash>)>,
}

impl Writes {
    /// CAS write through [`Vault::write_path`]. `Stale` becomes [`OpsError::Stale`].
    pub(crate) fn write<F: Fs>(
        &mut self,
        ctx: &OpsCtx<'_, F>,
        path: &VaultPath,
        expect: Option<ContentHash>,
        bytes: &[u8],
    ) -> Result<ContentHash, OpsError> {
        match ctx.vault.write_path(path, expect, bytes)? {
            WriteOutcome::Written { hash, displaced } => {
                if let Some(d) = displaced {
                    self.displaced.push((d, expect));
                }
                Ok(hash)
            }
            WriteOutcome::Stale { current, displaced } => {
                // An earlier external text replaced by a newer one while we undid our
                // swap: it stays next to the note as a displaced file.
                drop(displaced);
                Err(OpsError::Stale { current })
            }
        }
    }

    /// Deletes displaced files that still hold exactly the bytes the write was based
    /// on (the write verified that when it swapped). A file that differs (a writer
    /// with the old file still open wrote into it) is left for the user.
    pub(crate) fn settle<F: Fs>(self, ctx: &OpsCtx<'_, F>) {
        let fs = ctx.vault.fs();
        for (d, expect) in self.displaced {
            if let Some(h) = ctx.settle_hook {
                h(&d);
            }
            if let Settled::Stable { hash, .. } = settle(fs, &d, &RealSleeper, false)
                && Some(hash) == expect
            {
                let _ = fs.remove(&d);
            }
        }
    }
}
