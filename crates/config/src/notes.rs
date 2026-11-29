//! The vault's `.notes.toml`: one loader for the repository table (`[[repo]]`, used by
//! `yantt-vcs`) and the task settings (`[todo]`).
//!
//! ```toml
//! [[repo]]
//! path = "thesis"
//! mode = "shared"          # "backup" | "shared"
//! kind = "overleaf"        # "plain" (default) | "overleaf"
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
                    path: "thesis".into(),
                    mode: RepoMode::Shared,
                    kind: RepoKind::Overleaf
                },
                RepoEntry {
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
}
