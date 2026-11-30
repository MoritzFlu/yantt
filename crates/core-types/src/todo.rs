//! Data types of the task tracker, shared by the config loader, the index, the
//! operations and the UI protocol. Task files are Markdown notes (`todos/<group>.md`),
//! see `docs/agents.md`.

use crate::{ContentHash, VaultPath};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// What a status means for the checkbox, Today and the "open" filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TodoCategory {
    /// Not started (`[ ]`).
    Open,
    /// In progress (`[ ]`, always part of Today).
    Active,
    /// Finished (`[x]`).
    Done,
}

/// A user-defined status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TodoStatus {
    /// Unique name (`[a-z0-9-]+`).
    pub name: String,
    /// Meaning.
    pub category: TodoCategory,
    /// Task role name without the `task.` prefix: `red orange yellow green teal blue
    /// purple gray` (CSS `--y-task-<color>`).
    pub color: String,
    /// One-letter shortcut.
    pub key: Option<String>,
}

/// The `[todo]` table of `.notes.toml`, validated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TodoSettings {
    /// Folder of the group files.
    pub dir: String,
    /// Group a task goes to unless told otherwise (`inbox`).
    pub default_group: String,
    /// Show the tasks of ordinary notes by default.
    pub show_note_tasks: bool,
    /// Statuses in menu order.
    pub statuses: Vec<TodoStatus>,
    /// Problems found while reading `.notes.toml`.
    pub warnings: Vec<String>,
}

impl Default for TodoSettings {
    fn default() -> Self {
        let st = |name: &str, category, color: &str, key: &str| TodoStatus {
            name: name.into(),
            category,
            color: color.into(),
            key: Some(key.into()),
        };
        Self {
            dir: "todos".into(),
            default_group: "inbox".into(),
            show_note_tasks: false,
            statuses: vec![
                st("open", TodoCategory::Open, "gray", "o"),
                st("in-progress", TodoCategory::Active, "blue", "i"),
                st("done", TodoCategory::Done, "green", "d"),
            ],
            warnings: Vec::new(),
        }
    }
}

impl TodoSettings {
    /// The status called `name`.
    #[must_use]
    pub fn status(&self, name: &str) -> Option<&TodoStatus> {
        self.statuses.iter().find(|s| s.name == name)
    }

    /// The status a bare `[ ]` (`done` false) or `[x]` line has: the first of
    /// category `open` (resp. `done`).
    #[must_use]
    pub fn default_status(&self, done: bool) -> &TodoStatus {
        let want = if done {
            TodoCategory::Done
        } else {
            TodoCategory::Open
        };
        // Validation guarantees both categories exist.
        self.statuses
            .iter()
            .find(|s| s.category == want)
            .unwrap_or(&self.statuses[0])
    }
}

/// One task of a group file (or, with `note_task`, of an ordinary note).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TodoItem {
    /// File.
    pub path: VaultPath,
    /// 1-based line.
    pub line: u32,
    /// Group id (file stem); for a note task the note's path.
    pub group: String,
    /// Text without inline fields and block id.
    pub text: String,
    /// Status name.
    pub status: String,
    /// Category of the status.
    pub category: TodoCategory,
    /// Block id (`t-xxxxxx`), once the task was edited.
    pub id: Option<String>,
    /// `scheduled::` date.
    pub scheduled: Option<String>,
    /// `due::` date.
    pub due: Option<String>,
    /// `done::` date.
    pub done_date: Option<String>,
    /// Other inline fields, in file order.
    pub fields: Vec<(String, String)>,
    /// Nested sub-tasks: `(done, total)`.
    pub subtasks: Option<(u32, u32)>,
    /// The nested sub-tasks as `(done, text)`, for the expandable row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub subtask_items: Option<Vec<(bool, String)>>,
    /// Part of the Today view.
    pub today: bool,
    /// Due or scheduled before today and not done.
    pub overdue: bool,
    /// Hash of the whole file (use as `expect`).
    pub file_hash: ContentHash,
    /// Hash of text and fields (identity when there is no id).
    pub key: ContentHash,
    /// A task of an ordinary note (read-only status).
    pub note_task: bool,
}

/// A group file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TodoGroup {
    /// File stem.
    pub id: String,
    /// First `# ` heading, else the id.
    pub name: String,
    /// The file.
    pub path: VaultPath,
    /// Frontmatter `color:` (task role name), if valid.
    pub color: Option<String>,
    /// Tasks not done.
    pub open: u32,
    /// Tasks done.
    pub done: u32,
    /// Hash of the file.
    pub hash: ContentHash,
}

/// Selection of tasks, served from the index.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct TodoQuery {
    /// Group ids (empty: all).
    pub groups: Vec<String>,
    /// Status names (empty: all).
    pub statuses: Vec<String>,
    /// Only the Today view.
    pub today: bool,
    /// Only tasks that are not done.
    pub open: bool,
    /// Case-insensitive substring of the text.
    pub text: Option<String>,
    /// Scheduled on or before this date.
    pub scheduled_before: Option<String>,
    /// Due on or before this date.
    pub due_before: Option<String>,
    /// Include the tasks of ordinary notes.
    pub include_notes: bool,
}

/// Which task an operation means. `id` is preferred; without it the task is the one
/// at `line` of a file whose hash is the operation's `expect`, or (when the file
/// changed) the only one whose text and fields hash to `key`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct TodoRef {
    /// File (optional with an id: the index finds it).
    pub path: Option<VaultPath>,
    /// Block id (`t-xxxxxx`).
    pub id: Option<String>,
    /// 1-based line.
    pub line: Option<u32>,
    /// `TodoItem::key`.
    pub key: Option<ContentHash>,
}

/// What a delete removed, enough to put it back exactly (`TodoInsertAt`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TodoRemoved {
    /// 1-based line the block started at.
    pub line: u32,
    /// The lines of the task and its continuation lines, without line terminators.
    pub block: Vec<String>,
    /// Block id of the closest task above the removed one (the fallback anchor).
    pub after_id: Option<String>,
}

/// Result of a task or group write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TodoWrite {
    /// The file that now holds the task (the group file for group operations).
    pub path: VaultPath,
    /// Its hash after the write (before it, for a removed file).
    pub hash: ContentHash,
    /// Line of the task (0 for group operations and deletions).
    pub line: u32,
    /// Block id of the task, if it has one.
    pub id: Option<String>,
    /// `false` if nothing had to change.
    pub changed: bool,
    /// Every file written or created.
    pub written: Vec<VaultPath>,
    /// Files removed.
    pub removed: Vec<VaultPath>,
    /// For a task deletion: what was removed.
    #[serde(default)]
    pub removed_block: Option<TodoRemoved>,
}

/// Colour names a status or group may use: the `task.<name>` roles of every theme.
pub const TASK_COLORS: &[&str] = &[
    "red", "orange", "yellow", "green", "teal", "blue", "purple", "gray",
];

/// Whether `s` is a valid status name or group id: `[a-z0-9-]+`.
#[must_use]
pub fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A group id for a display name: lowercase ASCII letters and digits, other runs
/// become one `-`; `None` if nothing is left.
#[must_use]
pub fn slugify(name: &str) -> Option<String> {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_owned();
    (!out.is_empty()).then_some(out)
}

/// A colour name as written in `.notes.toml` or frontmatter (`blue` or `task.blue`).
///
/// # Errors
/// A warning text for hex colours and unknown names (callers fall back to `gray`).
pub fn normalize_color(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    let short = name
        .strip_prefix("task.")
        .unwrap_or(name)
        .to_ascii_lowercase();
    if TASK_COLORS.contains(&short.as_str()) {
        Ok(short)
    } else if name.starts_with('#') {
        Err(format!(
            "colour {raw:?}: use a task colour name ({}), not hex",
            TASK_COLORS.join(" ")
        ))
    } else {
        Err(format!(
            "unknown colour {raw:?} (known: {})",
            TASK_COLORS.join(" ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_colours() {
        assert!(is_slug("in-progress") && !is_slug("In") && !is_slug("") && !is_slug("a b"));
        assert_eq!(
            slugify("Paper: TSN scheduling!").as_deref(),
            Some("paper-tsn-scheduling")
        );
        assert_eq!(slugify("  --  "), None);
        assert_eq!(normalize_color("task.Blue").as_deref(), Ok("blue"));
        assert_eq!(normalize_color("teal").as_deref(), Ok("teal"));
        assert!(normalize_color("#ff0000").unwrap_err().contains("not hex"));
        assert!(normalize_color("fgMuted").unwrap_err().contains("unknown"));
    }
}
