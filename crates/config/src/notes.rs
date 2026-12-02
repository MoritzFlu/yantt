//! The vault's `.notes.toml`: one loader for the repository table (`[[repo]]`, used by
//! `yantt-vcs`) and the task settings (`[todo]`).
//!
//! ```toml
//! [[repo]]
//! path = "thesis"
//! mode = "shared"          # "backup" | "shared"
//! kind = "overleaf"        # "plain" (default) | "overleaf"
//! metadata = "off"         # "full" | "minimal" | "off" (default: see below)
//!
//! [todo]
//! dir = "todos"            # one Markdown file per group
//! default_group = "inbox"
//! show_note_tasks = false
//!
//! [[todo.status]]
//! name = "in-progress"     # [a-z0-9-]+, unique
//! category = "active"      # open | active | done
//! color = "blue"           # task colour name, never hex
//! key = "i"                # optional one-letter shortcut
//! ```
//!
//! `metadata` says how much YANTT metadata (frontmatter, inline task fields, block
//! ids) the app writes into the repository's notes on its own. Without the key it
//! follows the repository: `full` for backup, `minimal` for shared and `off` for
//! Overleaf ([`RepoEntry::metadata_level`]). The default is never written into the
//! file.
//!
//! A broken `[[repo]]` table or invalid TOML is an error (the caller keeps its last
//! good map). Everything in `[todo]` is validated leniently: a problem becomes a
//! warning and the default is used. Unknown top-level keys only warn.

use serde::Deserialize;
use std::path::Path;
use yantt_core_types::{
    TodoCategory, TodoSettings, TodoStatus, VaultPath, is_slug, normalize_color,
};

/// Name of the file in the vault root.
pub const NOTES_FILE: &str = ".notes.toml";

/// What a `.notes.toml` created by the app contains: the `[todo]` defaults, commented out
/// (parses like an empty file).
pub const DEFAULT_FILE: &str = r##"# Vault settings. Uncomment and edit.
#
# Task statuses (Tasks tab). Name, category (open | active | done), colour and key are yours.
# Colours: red orange yellow green teal blue purple gray. The first status of a category is
# the default for it; list order is the order in the status menu.
#
# [todo]
# dir = "todos"
# default_group = "inbox"
# show_note_tasks = false
#
# [[todo.status]]
# name = "open"
# category = "open"
# color = "gray"
# key = "o"
#
# [[todo.status]]
# name = "in-progress"
# category = "active"
# color = "blue"
# key = "i"
#
# [[todo.status]]
# name = "done"
# category = "done"
# color = "green"
# key = "d"
#
# Git repositories inside the vault:
#
# [[repo]]
# path = "thesis"
# mode = "shared"       # "backup" | "shared"
# kind = "overleaf"     # "plain" (default) | "overleaf"
# metadata = "off"      # "full" | "minimal" | "off"; default: full for backup,
#                       # minimal for shared, off for overleaf
"##;

/// How a repository is committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepoMode {
    /// Auto-committed and pushed.
    Backup,
    /// Never committed or pushed automatically.
    Shared,
}

impl RepoMode {
    /// The spelling in `.notes.toml` (what `serde` accepts).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Backup => "backup",
            Self::Shared => "shared",
        }
    }
}

impl From<yantt_core_types::GitMode> for RepoMode {
    fn from(m: yantt_core_types::GitMode) -> Self {
        match m {
            yantt_core_types::GitMode::Backup => Self::Backup,
            yantt_core_types::GitMode::Shared => Self::Shared,
        }
    }
}

impl From<yantt_core_types::GitMetadata> for Metadata {
    fn from(m: yantt_core_types::GitMetadata) -> Self {
        match m {
            yantt_core_types::GitMetadata::Full => Self::Full,
            yantt_core_types::GitMetadata::Minimal => Self::Minimal,
            yantt_core_types::GitMetadata::Off => Self::Off,
        }
    }
}

impl From<Metadata> for yantt_core_types::GitMetadata {
    fn from(m: Metadata) -> Self {
        match m {
            Metadata::Full => Self::Full,
            Metadata::Minimal => Self::Minimal,
            Metadata::Off => Self::Off,
        }
    }
}

impl From<RepoMode> for yantt_core_types::GitMode {
    fn from(m: RepoMode) -> Self {
        match m {
            RepoMode::Backup => Self::Backup,
            RepoMode::Shared => Self::Shared,
        }
    }
}

/// Where a repository comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepoKind {
    /// An ordinary repository.
    #[default]
    Plain,
    /// An Overleaf git-bridge clone.
    Overleaf,
}

impl RepoKind {
    /// The spelling in `.notes.toml` (what `serde` accepts).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Overleaf => "overleaf",
        }
    }
}

/// How much YANTT metadata the app writes into a repository's notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Metadata {
    /// Frontmatter of new notes, task block ids, inline task fields.
    Full,
    /// Only what the user asks for: no automatic frontmatter, no silent block ids,
    /// no automatic `done::` field.
    Minimal,
    /// No frontmatter and no inline task fields at all; such writes are refused.
    Off,
}

impl Metadata {
    /// The spelling in `.notes.toml` (what `serde` accepts).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Minimal => "minimal",
            Self::Off => "off",
        }
    }

    /// The level of a repository without a `metadata` key: `off` for Overleaf,
    /// else `full` for backup and `minimal` for shared.
    #[must_use]
    pub fn default_for(mode: RepoMode, kind: RepoKind) -> Self {
        match (kind, mode) {
            (RepoKind::Overleaf, _) => Self::Off,
            (RepoKind::Plain, RepoMode::Backup) => Self::Full,
            (RepoKind::Plain, RepoMode::Shared) => Self::Minimal,
        }
    }
}

/// One `[[repo]]` entry as written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RepoEntry {
    /// Path relative to the vault.
    pub path: String,
    /// Mode.
    pub mode: RepoMode,
    /// Kind.
    #[serde(default)]
    pub kind: RepoKind,
    /// The folders a sparse clone checks out (cone mode); `None`: everything.
    /// Git's own sparse-checkout file is authoritative locally; this records the
    /// choice so that it can be rebuilt elsewhere.
    #[serde(default)]
    pub folders: Option<Vec<String>>,
    /// The `metadata` key as written (`None`: the default of the mode and kind).
    #[serde(default)]
    pub metadata: Option<Metadata>,
}

impl RepoEntry {
    /// The metadata level in effect: the `metadata` key, else the default of the
    /// mode and kind ([`Metadata::default_for`]).
    #[must_use]
    pub fn metadata_level(&self) -> Metadata {
        self.metadata
            .unwrap_or_else(|| Metadata::default_for(self.mode, self.kind))
    }
}

/// Parsed `.notes.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotesFile {
    /// `[[repo]]` entries in file order (not validated against the file system).
    pub repos: Vec<RepoEntry>,
    /// Task settings (defaults when the table is absent).
    pub todo: TodoSettings,
    /// Warnings (the same list is in `todo.warnings`).
    pub warnings: Vec<String>,
}

#[derive(Deserialize, Default)]
struct RawFile {
    #[serde(default)]
    repo: Vec<RepoEntry>,
    #[serde(default)]
    todo: Option<toml::Value>,
}

const NOTES_ID: &str = NOTES_FILE;

fn folders_array(f: &[String]) -> toml_edit::Array {
    f.iter().map(String::as_str).collect()
}

fn doc_of(text: &str) -> Result<toml_edit::DocumentMut, String> {
    text.parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())
}

/// `text` with a `[[repo]]` table for `entry` appended. Everything else
/// (comments, `[todo]`, the order of keys) stays byte for byte; strings are
/// escaped by the TOML writer.
///
/// # Errors
/// `text` is not valid TOML, or `repo` is not an array of tables.
pub fn append_repo(text: &str, entry: &RepoEntry) -> Result<String, String> {
    // The new table is rendered on its own and appended as text: toml_edit would
    // move a comment at the end of the file behind it.
    let old = doc_of(text)?;
    if old.get("repo").is_some_and(|r| !r.is_array_of_tables()) {
        return Err("`repo` is not an array of [[repo]] tables".into());
    }
    let mut t = toml_edit::Table::new();
    t.insert("path", toml_edit::value(entry.path.as_str()));
    t.insert("mode", toml_edit::value(entry.mode.as_str()));
    t.insert("kind", toml_edit::value(entry.kind.as_str()));
    if let Some(f) = &entry.folders {
        t.insert("folders", toml_edit::value(folders_array(f)));
    }
    if let Some(m) = entry.metadata {
        t.insert("metadata", toml_edit::value(m.as_str()));
    }
    let mut tables = toml_edit::ArrayOfTables::new();
    tables.push(t);
    let mut one = toml_edit::DocumentMut::new();
    one.insert("repo", toml_edit::Item::ArrayOfTables(tables));
    let mut out = text.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(&one.to_string());
    doc_of(&out)?;
    Ok(out)
}

/// `text` with `folders` of the `[[repo]]` entry `path` set (`None` removes the
/// key: everything is checked out). The rest of the file stays as it was.
///
/// # Errors
/// `text` is not valid TOML, or has no such entry.
pub fn set_repo_folders(
    text: &str,
    path: &str,
    folders: Option<&[String]>,
) -> Result<String, String> {
    edit_repo_table(text, path, |t| {
        match folders {
            Some(f) => {
                t.insert("folders", toml_edit::value(folders_array(f)));
            }
            None => {
                t.remove("folders");
            }
        }
        Ok(())
    })
}

/// `text` with `mode` and `metadata` of the `[[repo]]` entry `path` set where
/// given (`None`: left as it is). Comments and other keys stay.
///
/// # Errors
/// `text` is not valid TOML, or has no such entry.
pub fn set_repo_config(
    text: &str,
    path: &str,
    mode: Option<RepoMode>,
    metadata: Option<Metadata>,
) -> Result<String, String> {
    edit_repo_table(text, path, |t| {
        if let Some(m) = mode {
            set_keeping_decor(t, "mode", m.as_str());
        }
        if let Some(m) = metadata {
            set_keeping_decor(t, "metadata", m.as_str());
        }
        Ok(())
    })
}

/// `text` with the `path` of the `[[repo]]` entry `from` changed to `to`.
///
/// # Errors
/// `text` is not valid TOML, has no entry `from`, or already one for `to`.
pub fn set_repo_path(text: &str, from: &str, to: &str) -> Result<String, String> {
    if parse(text)?.repos.iter().any(|r| r.path == to) {
        return Err(format!("there is a [[repo]] entry for {to:?} already"));
    }
    edit_repo_table(text, from, |t| {
        set_keeping_decor(t, "path", to);
        Ok(())
    })
}

/// Sets a string value, keeping the comment after an existing one.
fn set_keeping_decor(t: &mut toml_edit::Table, key: &str, v: &str) {
    match t.get_mut(key).and_then(toml_edit::Item::as_value_mut) {
        Some(old) => {
            let decor = old.decor().clone();
            *old = toml_edit::Value::from(v);
            *old.decor_mut() = decor;
        }
        None => {
            t.insert(key, toml_edit::value(v));
        }
    }
}

fn edit_repo_table(
    text: &str,
    path: &str,
    f: impl FnOnce(&mut toml_edit::Table) -> Result<(), String>,
) -> Result<String, String> {
    let mut doc = doc_of(text)?;
    let tables = doc
        .get_mut("repo")
        .and_then(toml_edit::Item::as_array_of_tables_mut)
        .ok_or("this .notes.toml has no [[repo]] entries")?;
    let t = tables
        .iter_mut()
        .find(|t| t.get("path").and_then(toml_edit::Item::as_str) == Some(path))
        .ok_or_else(|| format!("no [[repo]] entry for {path:?}"))?;
    f(t)?;
    Ok(doc.to_string())
}

/// Parses the text of `.notes.toml` (empty text is valid).
///
/// # Errors
/// Invalid TOML or a malformed `[[repo]]` entry, with line and column.
pub fn parse(text: &str) -> Result<NotesFile, String> {
    let raw: RawFile = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut warnings = Vec::new();
    if let Ok(t) = toml::from_str::<toml::Table>(text) {
        for k in t.keys() {
            if !["repo", "todo"].contains(&k.as_str()) {
                warnings.push(format!("{NOTES_ID}: unknown key {k} (ignored)"));
            }
        }
    }
    let todo = match raw.todo {
        None => TodoSettings::default(),
        Some(v) => parse_todo(&v, &mut warnings),
    };
    let mut file = NotesFile {
        repos: raw.repo,
        todo,
        warnings,
    };
    file.todo.warnings.clone_from(&file.warnings);
    Ok(file)
}

/// Reads `<root>/.notes.toml` (a missing file is the defaults).
///
/// # Errors
/// An unreadable file or [`parse`] errors.
pub fn load(root: &Path) -> Result<NotesFile, String> {
    match std::fs::read_to_string(root.join(NOTES_FILE)) {
        Ok(t) => parse(&t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(NotesFile::default()),
        Err(e) => Err(e.to_string()),
    }
}

fn parse_todo(v: &toml::Value, w: &mut Vec<String>) -> TodoSettings {
    let mut s = TodoSettings::default();
    let warn = |w: &mut Vec<String>, m: String| w.push(format!("{NOTES_ID}: todo: {m}"));
    let Some(t) = v.as_table() else {
        warn(w, "must be a table (ignored)".into());
        return s;
    };
    for k in t.keys() {
        if !["dir", "default_group", "show_note_tasks", "status"].contains(&k.as_str()) {
            warn(w, format!("unknown key {k} (ignored)"));
        }
    }
    if let Some(d) = t.get("dir") {
        match d.as_str() {
            Some(d) if VaultPath::from_rel(d).is_ok() && !d.ends_with('/') => {
                d.clone_into(&mut s.dir)
            }
            _ => warn(
                w,
                format!("dir {d} must be a relative folder; using {:?}", s.dir),
            ),
        }
    }
    if let Some(g) = t.get("default_group") {
        match g.as_str() {
            Some(g) if is_slug(g) => g.clone_into(&mut s.default_group),
            _ => warn(
                w,
                format!(
                    "default_group {g} must match [a-z0-9-]+; using {:?}",
                    s.default_group
                ),
            ),
        }
    }
    if let Some(b) = t.get("show_note_tasks") {
        match b.as_bool() {
            Some(b) => s.show_note_tasks = b,
            None => warn(w, "show_note_tasks must be true or false".into()),
        }
    }
    if let Some(list) = t.get("status")
        && let Some(st) = parse_statuses(list, w)
    {
        s.statuses = st;
    }
    s
}

fn parse_statuses(list: &toml::Value, w: &mut Vec<String>) -> Option<Vec<TodoStatus>> {
    let warn = |w: &mut Vec<String>, m: String| w.push(format!("{NOTES_ID}: todo.status: {m}"));
    let Some(arr) = list.as_array() else {
        warn(
            w,
            "must be an array of tables ([[todo.status]]); using the defaults".into(),
        );
        return None;
    };
    let mut out: Vec<TodoStatus> = Vec::new();
    for (i, item) in arr.iter().enumerate() {
        let n = i + 1;
        let Some(t) = item.as_table() else {
            warn(w, format!("entry {n} is not a table (skipped)"));
            continue;
        };
        for k in t.keys() {
            if !["name", "category", "color", "key"].contains(&k.as_str()) {
                warn(w, format!("entry {n}: unknown key {k} (ignored)"));
            }
        }
        let name = t.get("name").and_then(toml::Value::as_str).unwrap_or("");
        if !is_slug(name) {
            warn(
                w,
                format!("entry {n}: name {name:?} must match [a-z0-9-]+ (skipped)"),
            );
            continue;
        }
        if out.iter().any(|s| s.name == name) {
            warn(w, format!("entry {n}: duplicate name {name:?} (skipped)"));
            continue;
        }
        let category = match t.get("category").and_then(toml::Value::as_str) {
            Some("open") => TodoCategory::Open,
            Some("active") => TodoCategory::Active,
            Some("done") => TodoCategory::Done,
            _ => {
                warn(
                    w,
                    format!("{name}: category must be open, active or done (skipped)"),
                );
                continue;
            }
        };
        let color = match t.get("color") {
            None => "gray".to_owned(),
            Some(c) => match c.as_str().map(normalize_color) {
                Some(Ok(c)) => c,
                Some(Err(m)) => {
                    warn(w, format!("{name}: {m}; using gray"));
                    "gray".to_owned()
                }
                None => {
                    warn(w, format!("{name}: color must be a string; using gray"));
                    "gray".to_owned()
                }
            },
        };
        let mut key = t
            .get("key")
            .and_then(toml::Value::as_str)
            .map(str::to_owned);
        if let Some(k) = &key {
            let ok = k.chars().count() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric());
            if !ok || out.iter().any(|s| s.key.as_deref() == Some(k)) {
                warn(
                    w,
                    format!("{name}: key {k:?} must be one unused letter or digit (ignored)"),
                );
                key = None;
            }
        }
        out.push(TodoStatus {
            name: name.to_owned(),
            category,
            color,
            key,
        });
    }
    let has = |c: TodoCategory| out.iter().any(|s| s.category == c);
    if !has(TodoCategory::Open) || !has(TodoCategory::Done) {
        warn(
            w,
            "needs at least one status of category open and one of category done; using the defaults".into(),
        );
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yantt_core_types::TASK_COLORS;

    #[test]
    fn defaults() {
        let f = parse("").unwrap();
        assert!(f.repos.is_empty() && f.warnings.is_empty());
        let names: Vec<_> = f
            .todo
            .statuses
            .iter()
            .map(|s| (s.name.as_str(), s.category))
            .collect();
        assert_eq!(
            names,
            [
                ("open", TodoCategory::Open),
                ("in-progress", TodoCategory::Active),
                ("done", TodoCategory::Done)
            ]
        );
        assert_eq!(f.todo.dir, "todos");
        assert_eq!(f.todo.default_group, "inbox");
    }

    const BOTH: &str = r#"
[[repo]]
path = "thesis"
mode = "shared"
kind = "overleaf"

[todo]
dir = "tasks"
default_group = "inbox"
show_note_tasks = true

[[todo.status]]
name = "open"
category = "open"
color = "task.gray"
key = "o"

[[todo.status]]
name = "waiting"
category = "active"
color = "orange"
key = "w"

[[todo.status]]
name = "done"
category = "done"
color = "green"
"#;

    #[test]
    fn repo_and_todo_together() {
        let f = parse(BOTH).unwrap();
        assert_eq!(f.repos.len(), 1);
        assert_eq!(f.repos[0].kind, RepoKind::Overleaf);
        assert_eq!(f.todo.dir, "tasks");
        assert!(f.todo.show_note_tasks);
        assert_eq!(f.todo.statuses.len(), 3);
        assert_eq!(f.todo.statuses[0].color, "gray");
        assert_eq!(f.todo.statuses[1].key.as_deref(), Some("w"));
        assert_eq!(f.todo.statuses[2].key, None);
        assert!(f.warnings.is_empty(), "{:?}", f.warnings);
    }

    #[test]
    fn validation_warns_and_falls_back() {
        let f = parse(
            r##"
title = "x"
[todo]
dir = "../x"
bogus = 1
[[todo.status]]
name = "Bad Name"
category = "open"
[[todo.status]]
name = "a"
category = "open"
color = "#ff0000"
key = "a"
[[todo.status]]
name = "a"
category = "done"
[[todo.status]]
name = "b"
category = "done"
color = "fgMuted"
key = "a"
"##,
        )
        .unwrap();
        let w = f.warnings.join("\n");
        for needle in [
            "unknown key title",
            "dir",
            "unknown key bogus",
            "Bad Name",
            "not hex",
            "duplicate",
            "unknown colour",
            "key \"a\"",
        ] {
            assert!(w.contains(needle), "{needle} in:\n{w}");
        }
        assert_eq!(f.todo.dir, "todos");
        let s: Vec<_> = f
            .todo
            .statuses
            .iter()
            .map(|s| (s.name.as_str(), s.color.as_str()))
            .collect();
        assert_eq!(s, [("a", "gray"), ("b", "gray")]);
    }

    #[test]
    fn missing_done_category_uses_defaults() {
        let f = parse("[[todo.status]]\nname = \"x\"\ncategory = \"open\"\n").unwrap();
        assert_eq!(f.todo.statuses, TodoSettings::default().statuses);
        assert!(f.warnings[0].contains("category open and one of category done"));
        assert_eq!(f.todo.warnings, f.warnings);
    }

    #[test]
    fn a_repo_only_file_from_before_the_todo_table_parses_as_it_did() {
        let old = "# my notes\n[[repo]]\npath = \"thesis\"\nmode = \"shared\"\nkind = \"overleaf\"\n\n[[repo]]\npath = \"plain\"\nmode = \"backup\"\n";
        let f = parse(old).unwrap();
        assert_eq!(
            f.repos,
            [
                RepoEntry {
                    folders: None,
                    metadata: None,
                    path: "thesis".into(),
                    mode: RepoMode::Shared,
                    kind: RepoKind::Overleaf
                },
                RepoEntry {
                    folders: None,
                    metadata: None,
                    path: "plain".into(),
                    mode: RepoMode::Backup,
                    kind: RepoKind::Plain
                }
            ]
        );
        assert_eq!(f.todo, TodoSettings::default());
        assert!(f.warnings.is_empty());
    }

    #[test]
    fn an_unknown_top_level_table_warns_and_does_not_fail() {
        let f = parse("[[repo]]\npath = \"a\"\nmode = \"backup\"\n\n[appearance]\nx = 1\n\n[appearance.sub]\ny = 2\n").unwrap();
        assert_eq!(f.repos.len(), 1);
        assert_eq!(f.warnings.len(), 1, "{:?}", f.warnings);
        assert!(f.warnings[0].contains("unknown key appearance"));
        assert_eq!(f.todo.warnings, f.warnings);
        assert_eq!(f.todo.statuses, TodoSettings::default().statuses);
    }

    #[test]
    fn the_default_file_parses_like_an_empty_one() {
        assert_eq!(parse(DEFAULT_FILE).unwrap(), parse("").unwrap());
        // Uncommented, it is valid and equals the defaults.
        let live: String = DEFAULT_FILE
            .lines()
            .filter(|l| l.starts_with("# [") || l.starts_with("# ") && l.contains(" = "))
            .map(|l| l.trim_start_matches("# "))
            .filter(|l| {
                !l.contains("thesis")
                    && !l.contains("shared")
                    && !l.contains("overleaf")
                    && !l.starts_with("metadata")
                    && *l != "[[repo]]"
            })
            .collect::<Vec<_>>()
            .join("\n");
        let f = parse(&live).unwrap();
        assert!(f.warnings.is_empty(), "{:?}\n{live}", f.warnings);
        assert_eq!(f.todo.statuses, TodoSettings::default().statuses);
    }

    #[test]
    fn broken_repo_table_and_toml_are_errors() {
        assert!(parse("[[repo]]\npath = \"a\"\n").is_err());
        assert!(parse("[todo\n").is_err());
        let f = parse("todo = 3\n").unwrap();
        assert!(f.warnings[0].contains("must be a table"));
    }

    #[test]
    fn task_colours_match_theme_roles() {
        let roles: Vec<String> = TASK_COLORS.iter().map(|c| format!("task.{c}")).collect();
        let theme: Vec<String> = yantt_theme::TASK_ROLES
            .iter()
            .map(|r| (*r).to_owned())
            .collect();
        assert_eq!(roles, theme);
    }

    fn entry(path: &str, folders: Option<&[&str]>) -> RepoEntry {
        RepoEntry {
            path: path.into(),
            mode: RepoMode::Shared,
            kind: RepoKind::Plain,
            folders: folders.map(|f| f.iter().map(|s| (*s).to_owned()).collect()),
            metadata: None,
        }
    }

    #[test]
    fn append_keeps_comments_and_other_tables_and_escapes() {
        let old = "# my notes\n[todo]\ndir = \"tasks\" # where\n\n[[repo]]\npath = \"a\"\nmode = \"backup\"\n# trailing comment\n";
        let new = append_repo(old, &entry("we\"ird\\ dir", Some(&["x\"y", "b"]))).unwrap();
        assert!(new.starts_with(old), "{new}");
        let f = parse(&new).unwrap();
        assert_eq!(f.repos.len(), 2);
        assert_eq!(f.repos[1], entry("we\"ird\\ dir", Some(&["x\"y", "b"])));
        assert_eq!(f.todo.dir, "tasks");
        assert!(f.warnings.is_empty());
        // Into an empty file, and one without a final newline.
        let f = parse(&append_repo("", &entry("p", None)).unwrap()).unwrap();
        assert_eq!(f.repos, [entry("p", None)]);
        let f = parse(&append_repo("# x", &entry("p", None)).unwrap()).unwrap();
        assert_eq!(f.repos, [entry("p", None)]);
        assert!(append_repo("[[repo", &entry("p", None)).is_err());
    }

    #[test]
    fn folders_are_set_replaced_and_removed_in_place() {
        let old = "# head\n[[repo]]\npath = \"a\" # first\nmode = \"shared\"\n\n# second\n[[repo]]\npath = \"b\"\nmode = \"backup\"\nfolders = [\n  \"old\", # why\n]\n";
        let new = set_repo_folders(old, "a", Some(&["x".to_owned(), "y z".to_owned()])).unwrap();
        assert!(new.contains("# head") && new.contains("# first") && new.contains("# second"));
        let f = parse(&new).unwrap();
        assert_eq!(
            f.repos[0].folders.as_deref(),
            Some(&["x".to_owned(), "y z".to_owned()][..])
        );
        assert_eq!(f.repos[1].folders.as_deref(), Some(&["old".to_owned()][..]));
        let new = set_repo_folders(&new, "b", Some(&["n".to_owned()])).unwrap();
        assert_eq!(
            parse(&new).unwrap().repos[1].folders.as_deref(),
            Some(&["n".to_owned()][..])
        );
        let new = set_repo_folders(&new, "a", None).unwrap();
        assert_eq!(parse(&new).unwrap().repos[0].folders, None);
        assert!(set_repo_folders(&new, "zzz", None).is_err());
        assert!(set_repo_folders("", "a", None).is_err());
    }

    #[test]
    fn config_and_path_are_set_in_place() {
        let old = "# head\n[[repo]]\npath = \"a\" # where\nmode = \"shared\" # why\n\n[[repo]]\npath = \"b\"\nmode = \"backup\"\n";
        let new = set_repo_config(old, "a", Some(RepoMode::Backup), Some(Metadata::Off)).unwrap();
        assert!(
            new.contains("# head") && new.contains("# why") && new.contains("# where"),
            "{new}"
        );
        let f = parse(&new).unwrap();
        assert_eq!(
            (f.repos[0].mode, f.repos[0].metadata),
            (RepoMode::Backup, Some(Metadata::Off))
        );
        assert_eq!(f.repos[1].metadata, None);
        let same = set_repo_config(old, "a", None, None).unwrap();
        assert_eq!(same, old);
        let moved = set_repo_path(&new, "a", "c/d").unwrap();
        assert!(moved.contains("# where"), "{moved}");
        assert_eq!(parse(&moved).unwrap().repos[0].path, "c/d");
        assert!(set_repo_path(&new, "a", "b").is_err());
        assert!(set_repo_path(&new, "zz", "q").is_err());
        assert!(set_repo_config(old, "zz", None, None).is_err());
    }

    #[test]
    fn spellings_are_the_ones_serde_reads() {
        for m in [RepoMode::Backup, RepoMode::Shared] {
            let text = format!("[[repo]]\npath = \"p\"\nmode = \"{}\"\n", m.as_str());
            assert_eq!(parse(&text).unwrap().repos[0].mode, m);
        }
        for k in [RepoKind::Plain, RepoKind::Overleaf] {
            let text = format!(
                "[[repo]]\npath = \"p\"\nmode = \"shared\"\nkind = \"{}\"\n",
                k.as_str()
            );
            assert_eq!(parse(&text).unwrap().repos[0].kind, k);
        }
    }

    #[test]
    fn git_modes_convert() {
        use yantt_core_types::GitMode;
        assert_eq!(RepoMode::from(GitMode::Backup), RepoMode::Backup);
        assert_eq!(RepoMode::from(GitMode::Shared), RepoMode::Shared);
    }

    #[test]
    fn metadata_defaults_follow_mode_and_kind() {
        let f = parse(
            "[[repo]]\npath = \"b\"\nmode = \"backup\"\n\n[[repo]]\npath = \"s\"\nmode = \"shared\"\n\n[[repo]]\npath = \"o\"\nmode = \"shared\"\nkind = \"overleaf\"\n\n[[repo]]\npath = \"ob\"\nmode = \"backup\"\nkind = \"overleaf\"\n",
        )
        .unwrap();
        let got: Vec<_> = f.repos.iter().map(RepoEntry::metadata_level).collect();
        assert_eq!(
            got,
            [
                Metadata::Full,
                Metadata::Minimal,
                Metadata::Off,
                Metadata::Off
            ]
        );
        assert!(f.repos.iter().all(|r| r.metadata.is_none()));
    }

    #[test]
    fn metadata_key_overrides_the_default_and_is_validated() {
        for m in [Metadata::Full, Metadata::Minimal, Metadata::Off] {
            let text = format!(
                "[[repo]]\npath = \"p\"\nmode = \"shared\"\nkind = \"overleaf\"\nmetadata = \"{}\"\n",
                m.as_str()
            );
            let r = &parse(&text).unwrap().repos[0];
            assert_eq!((r.metadata, r.metadata_level()), (Some(m), m));
        }
        assert!(parse("[[repo]]\npath = \"p\"\nmode = \"shared\"\nmetadata = \"some\"\n").is_err());
    }

    #[test]
    fn append_writes_metadata_only_when_set() {
        let none = append_repo("", &entry("p", None)).unwrap();
        assert!(!none.contains("metadata"), "{none}");
        let mut e = entry("p", None);
        e.metadata = Some(Metadata::Off);
        let off = append_repo("", &e).unwrap();
        assert!(off.contains("metadata = \"off\""), "{off}");
        assert_eq!(parse(&off).unwrap().repos, [e]);
    }

    #[test]
    fn loading_never_writes_the_default_back() {
        let d = tempfile::tempdir().unwrap();
        let text = "# mine\n[[repo]]\npath = \"t\"   # thesis\nmode = \"shared\"\n";
        std::fs::write(d.path().join(NOTES_FILE), text).unwrap();
        let f = load(d.path()).unwrap();
        assert_eq!(f.repos[0].metadata_level(), Metadata::Minimal);
        let after = std::fs::read(d.path().join(NOTES_FILE)).unwrap();
        assert_eq!(after, text.as_bytes());
    }
}
