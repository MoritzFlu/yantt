//! The settings schema (one source of truth for the Settings view, the validation and
//! the documentation) and format-preserving writes to `config.toml`, `keymap.toml` and
//! `.notes.toml`.
//!
//! Writes go through [`edit`] / [`write_file`]: the edited text keeps every comment and
//! the original formatting. A key whose default sits in the shipped template as a
//! commented line (`# font_size = 17`) is written in place of that line (and the
//! commented `# [editor]` header above it is uncommented); resetting a key comments the
//! line again. Anything else goes through `toml_edit`. Every text strategy is verified
//! by parsing the result: if it is not exactly the old content plus the one change, the
//! `toml_edit` path is used instead.

use crate::{Config, Keymap, ThemeIds, notes};
use serde_json::{Value as Json, json};
use std::path::Path;
use std::sync::LazyLock;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, Value as EValue};
use yantt_core_types::{
    ContentHash, FieldError, KeyBind, LintRow, SettingDef, SettingEdit, SettingKind, SettingValue,
    SettingsFile, SettingsFileState, SettingsSnapshot, SettingsWritten, TASK_COLORS, TodoCategory,
    TodoStatus, UserCommandRow, VaultPath, is_slug,
};

fn def(
    key: &str,
    file: SettingsFile,
    section: &str,
    label: &str,
    description: &str,
    kind: SettingKind,
    default: Json,
) -> SettingDef {
    SettingDef {
        key: key.to_owned(),
        file,
        section: section.to_owned(),
        label: label.to_owned(),
        description: description.to_owned(),
        kind,
        default,
        restart: false,
    }
}

/// All scalar settings. Defaults equal the loader's defaults (a test checks it).
#[must_use]
pub fn schema() -> Vec<SettingDef> {
    use SettingKind::{Bool, Enum, Int, Path, Text, Theme, Url};
    use SettingsFile::{Config, Notes};
    vec![
        def(
            "theme",
            Config,
            "Appearance",
            "Theme",
            "Theme used at startup. The moon button switches within the pair for this session only.",
            Theme,
            Json::Null,
        ),
        def(
            "appearance.corners",
            Config,
            "Appearance",
            "Corners",
            "Corner style of buttons, panels and dialogs. Square keeps small pills, chips and dots round.",
            Enum {
                options: vec!["rounded".to_owned(), "square".to_owned()],
            },
            json!("rounded"),
        ),
        def(
            "editor.font_size",
            Config,
            "Editor",
            "Font size",
            "Font size of the editor text in px.",
            Int { min: 8, max: 48 },
            json!(17),
        ),
        def(
            "editor.line_width_ch",
            Config,
            "Editor",
            "Line width",
            "Width of the text column in characters.",
            Int { min: 30, max: 200 },
            json!(72),
        ),
        def(
            "terminal.claude",
            Config,
            "General",
            "Claude program",
            "Absolute path of the claude program that \"Claude: Send Selection\" starts (default: found on PATH). Asked about once per path.",
            Path,
            Json::Null,
        ),
        def(
            "tray.enabled",
            Config,
            "General",
            "Tray icon",
            "Show a tray icon with a menu of commands. Needs a desktop with a tray; the menu entries are [[tray.items]] in config.toml.",
            Bool,
            json!(true),
        ),
        def(
            "tray.close_to_tray",
            Config,
            "General",
            "Close to tray",
            "Closing the window hides it to the tray icon instead of quitting. Ignored when there is no tray.",
            Bool,
            json!(true),
        ),
        def(
            "zotero.url",
            Config,
            "Zotero",
            "Zotero URL",
            "Base URL of Zotero's local server (Better BibTeX).",
            Url,
            json!("http://localhost:23119"),
        ),
        def(
            "zotero.allow_remote",
            Config,
            "Zotero",
            "Allow a remote URL",
            "Accept a Zotero URL that is not on this machine. Only enable this for a server you trust.",
            Bool,
            json!(false),
        ),
        def(
            "zotero.export_path",
            Config,
            "Zotero",
            "Auto-export file",
            "Better BibTeX auto-export (CSL JSON or BibTeX) read when Zotero is not running.",
            Path,
            Json::Null,
        ),
        def(
            "zotero.literature_dir",
            Config,
            "Zotero",
            "Literature folder",
            "Vault folder of literature notes created from the citation card.",
            Text,
            json!("lit"),
        ),
        def(
            "plot.python",
            Config,
            "Plots / Export",
            "Python",
            "Interpreter that runs plot scripts (a path or a name on PATH). Default: python3.",
            Path,
            Json::Null,
        ),
        def(
            "plot.venv",
            Config,
            "Plots / Export",
            "Virtual environment",
            "Folder of a virtual environment; <folder>/bin/python is used. Python wins.",
            Path,
            Json::Null,
        ),
        def(
            "plot.timeout_s",
            Config,
            "Plots / Export",
            "Plot timeout (s)",
            "Seconds before a plot script is killed.",
            Int { min: 1, max: 3600 },
            json!(60),
        ),
        def(
            "export.subfolder",
            Config,
            "Plots / Export",
            "Export subfolder",
            "Folder inside an Overleaf repository that exports go to.",
            Text,
            json!("yantt-export"),
        ),
        def(
            "export.pandoc",
            Config,
            "Plots / Export",
            "Pandoc program",
            "The pandoc program (a path or a name on PATH).",
            Text,
            json!("pandoc"),
        ),
        def(
            "export.defaults",
            Config,
            "Plots / Export",
            "Pandoc defaults file",
            "A pandoc defaults file passed as -d (only if set).",
            Path,
            Json::Null,
        ),
        def(
            "todo.dir",
            Notes,
            "Tasks",
            "Task folder",
            "Vault folder with one Markdown file per task group.",
            Text,
            json!("todos"),
        ),
        def(
            "todo.default_group",
            Notes,
            "Tasks",
            "Default group",
            "Group a new task goes to unless told otherwise ([a-z0-9-]+).",
            Text,
            json!("inbox"),
        ),
        def(
            "todo.show_note_tasks",
            Notes,
            "Tasks",
            "Show tasks of notes",
            "Show the tasks of ordinary notes in the task view by default.",
            Bool,
            json!(false),
        ),
    ]
}

/// The schema entry for `key`.
#[must_use]
pub fn find(key: &str) -> Option<SettingDef> {
    schema().into_iter().find(|d| d.key == key)
}

/// File name of a settings file.
#[must_use]
pub fn file_name(file: SettingsFile) -> &'static str {
    match file {
        SettingsFile::Config => crate::CONFIG_FILE,
        SettingsFile::Keymap => crate::KEYMAP_FILE,
        SettingsFile::Notes => notes::NOTES_FILE,
        SettingsFile::UserCss => crate::USER_CSS_FILE,
    }
}

/// The commented default content of a settings file.
#[must_use]
pub fn template(file: SettingsFile) -> &'static str {
    match file {
        SettingsFile::Config => crate::DEFAULT_CONFIG,
        SettingsFile::Keymap => crate::DEFAULT_KEYMAP,
        SettingsFile::Notes => notes::DEFAULT_FILE,
        SettingsFile::UserCss => crate::DEFAULT_USER_CSS,
    }
}

/// Context for validation.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ctx<'a> {
    /// Ids of the available themes (empty: accept any id).
    pub themes: &'a [String],
}

fn field(key: &str, message: impl Into<String>) -> FieldError {
    FieldError {
        key: key.to_owned(),
        message: message.into(),
    }
}

// ---- values -------------------------------------------------------------------------

fn to_toml(v: &Json) -> Option<toml::Value> {
    match v {
        Json::Bool(b) => Some(toml::Value::Boolean(*b)),
        Json::String(s) => Some(toml::Value::String(s.clone())),
        Json::Number(n) => n.as_i64().map(toml::Value::Integer),
        _ => None,
    }
}

fn to_edit(v: &Json) -> Option<EValue> {
    match v {
        Json::Bool(b) => Some(EValue::from(*b)),
        Json::String(s) => Some(EValue::from(s.as_str())),
        Json::Number(n) => n.as_i64().map(EValue::from),
        _ => None,
    }
}

fn lookup<'a>(t: &'a toml::Table, path: &[&str]) -> Option<&'a toml::Value> {
    let (first, rest) = path.split_first()?;
    let v = t.get(*first)?;
    if rest.is_empty() {
        Some(v)
    } else {
        lookup(v.as_table()?, rest)
    }
}

fn set_path(t: &mut toml::Table, path: &[&str], v: Option<toml::Value>) {
    let Some((first, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        match v {
            Some(v) => {
                t.insert((*first).to_owned(), v);
            }
            None => {
                t.remove(*first);
            }
        }
        return;
    }
    let entry = t
        .entry((*first).to_owned())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()));
    if let Some(sub) = entry.as_table_mut() {
        set_path(sub, rest, v);
    }
}

fn parse_table(text: &str) -> Result<toml::Table, String> {
    toml::from_str::<toml::Table>(text).map_err(|e| describe(text, &e))
}

/// `line 3, column 7: message` for a TOML error (one line, for a status line).
fn describe(text: &str, e: &toml::de::Error) -> String {
    match e.span() {
        Some(s) => {
            let (l, c) = crate::line_col(text, s.start);
            format!("line {l}, column {c}: {}", e.message())
        }
        None => e.message().to_owned(),
    }
}

/// The same for the multi-line error text of `notes::parse`.
fn short_toml_error(m: &str) -> String {
    let first = m.lines().next().unwrap_or("");
    let last = m.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
    match first.strip_prefix("TOML parse error at ") {
        Some(rest) => format!("{rest}: {last}"),
        None => m.to_owned(),
    }
}

// ---- validation ---------------------------------------------------------------------

/// Checks `v` against the definition of `key`; `after` is the table the file would have
/// (for rules that involve a second key).
///
/// # Errors
/// The message to show next to the field.
pub fn validate_value(
    def: &SettingDef,
    v: &Json,
    after: &toml::Table,
    ctx: &Ctx<'_>,
) -> Result<(), String> {
    let text = |v: &Json| -> Result<String, String> {
        v.as_str()
            .map(str::to_owned)
            .ok_or_else(|| "must be text".to_owned())
    };
    match &def.kind {
        SettingKind::Int { min, max } => {
            let n = v.as_i64().ok_or("must be a whole number")?;
            if n < *min || n > *max {
                return Err(format!("must be between {min} and {max}"));
            }
        }
        SettingKind::Bool => {
            v.as_bool().ok_or("must be on or off")?;
        }
        SettingKind::Text | SettingKind::Path => {
            let s = text(v)?;
            if matches!(def.kind, SettingKind::Text) && s.trim().is_empty() {
                return Err("must not be empty".to_owned());
            }
            if s.contains('\n') {
                return Err("must be a single line".to_owned());
            }
        }
        SettingKind::Url => {
            let s = text(v)?;
            let s = s.trim();
            if !(s.starts_with("http://") || s.starts_with("https://")) || s.contains(' ') {
                return Err("must be an http:// or https:// URL".to_owned());
            }
        }
        SettingKind::Theme => {
            let s = text(v)?;
            if s.trim().is_empty() {
                return Err("must not be empty".to_owned());
            }
            if !ctx.themes.is_empty() && !ctx.themes.contains(&s) {
                return Err(format!("unknown theme {s:?}"));
            }
        }
        SettingKind::Enum { options } => {
            let s = text(v)?;
            if !options.contains(&s) {
                return Err(format!("must be one of {}", options.join(", ")));
            }
        }
    }
    let s = v.as_str().unwrap_or("");
    match def.key.as_str() {
        "zotero.url" => {
            let allow = lookup(after, &["zotero", "allow_remote"])
                .and_then(toml::Value::as_bool)
                .unwrap_or(false);
            if !allow && !crate::is_loopback_url(s) {
                return Err(
                    "is not on this machine; turn on \"Allow a remote URL\" first".to_owned(),
                );
            }
        }
        "zotero.literature_dir" | "todo.dir" => {
            if s.ends_with('/') || VaultPath::from_rel(s).is_err() {
                return Err(
                    "must be a folder inside the notes folder (no leading or trailing /)"
                        .to_owned(),
                );
            }
        }
        "todo.default_group" if !is_slug(s) => {
            return Err("may only contain a-z, 0-9 and -".to_owned());
        }
        _ => {}
    }
    Ok(())
}

/// Checks a status list; error keys are `todo.status[i].<field>` (or `todo.status`).
#[must_use]
pub fn validate_statuses(list: &[TodoStatus]) -> Vec<FieldError> {
    let mut out = Vec::new();
    let mut names = std::collections::HashSet::new();
    let mut keys = std::collections::HashSet::new();
    for (i, s) in list.iter().enumerate() {
        let k = |f: &str| format!("todo.status[{i}].{f}");
        if !is_slug(&s.name) {
            out.push(field(&k("name"), "may only contain a-z, 0-9 and -"));
        } else if !names.insert(s.name.clone()) {
            out.push(field(&k("name"), "is used twice"));
        }
        if !TASK_COLORS.contains(&s.color.as_str()) {
            out.push(field(&k("color"), "must be one of the task colours"));
        }
        if let Some(key) = &s.key {
            let ok = key.chars().count() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric());
            if !ok {
                out.push(field(&k("key"), "must be one letter or digit"));
            } else if !keys.insert(key.clone()) {
                out.push(field(&k("key"), "is used twice"));
            }
        }
    }
    let has = |c: TodoCategory| list.iter().any(|s| s.category == c);
    if !list.is_empty() && !has(TodoCategory::Open) {
        out.push(field(
            "todo.status",
            "needs at least one status of category open",
        ));
    }
    if !list.is_empty() && !has(TodoCategory::Done) {
        out.push(field(
            "todo.status",
            "needs at least one status of category done",
        ));
    }
    out
}

/// Checks a key binding list.
#[must_use]
pub fn validate_binds(list: &[KeyBind]) -> Vec<FieldError> {
    let mut out = Vec::new();
    for (i, b) in list.iter().enumerate() {
        if b.key.trim().is_empty() {
            out.push(field(&format!("bind[{i}].key"), "must not be empty"));
        }
    }
    out
}

/// Checks that `text` is valid for `file` (syntax and types); warnings are not errors.
///
/// # Errors
/// One file-level error with the position when known.
pub fn validate_text(file: SettingsFile, text: &str) -> Result<(), FieldError> {
    let bad = |e: toml::de::Error| {
        let (l, c) = e.span().map_or((0, 0), |s| crate::line_col(text, s.start));
        let at = if l > 0 {
            format!("line {l}, column {c}: ")
        } else {
            String::new()
        };
        field("", format!("{at}{}", e.message()))
    };
    match file {
        SettingsFile::Config => toml::from_str::<Config>(text).map(|_| ()).map_err(bad),
        SettingsFile::Keymap => toml::from_str::<Keymap>(text).map(|_| ()).map_err(bad),
        SettingsFile::Notes => notes::parse(text)
            .map(|_| ())
            .map_err(|m| field("", short_toml_error(&m))),
        SettingsFile::UserCss => Ok(()),
    }
}

// ---- text strategy ------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    Header {
        path: String,
        array: bool,
        commented: bool,
    },
    Key {
        name: String,
        commented: bool,
    },
    Other,
}

static HEADER: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^\s*(#\s*)?(\[\[?)\s*([A-Za-z0-9_\-.]+)\s*\]\]?\s*(#.*)?$").expect("regex")
});
static KEY: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^\s*(#\s*)?([A-Za-z0-9_\-]+)\s*=").expect("regex"));

fn classify(line: &str) -> Line {
    if let Some(c) = HEADER.captures(line) {
        let commented = c.get(1).is_some();
        // A commented header must be only the header (not trailing prose).
        if !(commented && c.get(4).is_some()) {
            return Line::Header {
                path: c[3].to_owned(),
                array: &c[2] == "[[",
                commented,
            };
        }
    }
    if let Some(c) = KEY.captures(line) {
        return Line::Key {
            name: c[2].to_owned(),
            commented: c.get(1).is_some(),
        };
    }
    Line::Other
}

/// For each line, the nearest header above it (`None` before the first header).
fn contexts(lines: &[Line]) -> Vec<Option<usize>> {
    let mut cur = None;
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let here = cur;
            if matches!(l, Line::Header { .. }) {
                cur = Some(i);
            }
            here
        })
        .collect()
}

fn join_lines(lines: &[String], trailing_newline: bool) -> String {
    let mut s = lines.join("\n");
    if trailing_newline {
        s.push('\n');
    }
    s
}

fn literal(v: &Json) -> Option<String> {
    to_edit(v).map(|e| e.to_string().trim().to_owned())
}

/// Tries to set `path` in place of its commented default line. `None` if the text has no
/// such line.
fn text_set(text: &str, path: &[&str], lit: &str) -> Option<String> {
    let (leaf, table_parts) = path.split_last()?;
    let table = table_parts.join(".");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let kinds: Vec<Line> = lines.iter().map(|l| classify(l)).collect();
    let ctx = contexts(&kinds);
    let header_of = |i: usize| -> Option<(&str, bool, bool)> {
        match &kinds[ctx[i]?] {
            Line::Header {
                path,
                array,
                commented,
            } => Some((path.as_str(), *array, *commented)),
            _ => None,
        }
    };
    let real_table_exists = kinds.iter().any(
        |l| matches!(l, Line::Header { path, array: false, commented: false } if *path == table),
    );
    for (i, k) in kinds.iter().enumerate() {
        let Line::Key {
            name,
            commented: true,
        } = k
        else {
            continue;
        };
        if name != leaf {
            continue;
        }
        let h = header_of(i);
        let hdr_idx = ctx[i];
        let ok = if table.is_empty() {
            h.is_none()
        } else if real_table_exists {
            matches!(h, Some((p, false, false)) if p == table)
        } else {
            matches!(h, Some((p, false, true)) if p == table)
        };
        if !ok {
            continue;
        }
        lines[i] = format!("{leaf} = {lit}");
        if !table.is_empty()
            && !real_table_exists
            && let Some(hi) = hdr_idx
        {
            lines[hi] = format!("[{table}]");
        }
        return Some(join_lines(&lines, text.ends_with('\n')));
    }
    None
}

/// Comments the real line of `path` (as `# key = default`). `None` if it is not a
/// plain one-line key in the expected table.
fn text_reset(text: &str, path: &[&str], commented: &str) -> Option<String> {
    let (leaf, table_parts) = path.split_last()?;
    let table = table_parts.join(".");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let kinds: Vec<Line> = lines.iter().map(|l| classify(l)).collect();
    let ctx = contexts(&kinds);
    for (i, k) in kinds.iter().enumerate() {
        let Line::Key {
            name,
            commented: false,
        } = k
        else {
            continue;
        };
        if name != leaf {
            continue;
        }
        let ok = match ctx[i].map(|h| &kinds[h]) {
            None => table.is_empty(),
            Some(Line::Header {
                path,
                array: false,
                commented: false,
            }) => *path == table,
            _ => false,
        };
        if !ok {
            continue;
        }
        let existing_comment = kinds.iter().enumerate().any(|(j, l)| {
            matches!(l, Line::Key { name, commented: true } if name == leaf) && ctx[j] == ctx[i]
        });
        let indent: String = lines[i].chars().take_while(|c| c.is_whitespace()).collect();
        if existing_comment {
            lines.remove(i);
        } else {
            lines[i] = format!("{indent}{commented}");
        }
        return Some(join_lines(&lines, text.ends_with('\n')));
    }
    None
}

/// The commented default line of `path` as the shipped template has it
/// (`# font_size = 17`), else one built from the schema default.
fn commented_default(file: SettingsFile, path: &[&str], default: &Json) -> String {
    let Some((leaf, table_parts)) = path.split_last() else {
        return String::new();
    };
    let table = table_parts.join(".");
    let text = template(file);
    let lines: Vec<&str> = text.lines().collect();
    let kinds: Vec<Line> = lines.iter().map(|l| classify(l)).collect();
    let ctx = contexts(&kinds);
    for (i, k) in kinds.iter().enumerate() {
        if matches!(k, Line::Key { name, commented: true } if name == leaf) {
            let in_table = match ctx[i].map(|h| &kinds[h]) {
                None => table.is_empty(),
                Some(Line::Header {
                    path, array: false, ..
                }) => *path == table,
                _ => false,
            };
            if in_table {
                return lines[i].to_owned();
            }
        }
    }
    format!(
        "# {leaf} = {}",
        literal(default).unwrap_or_else(|| "\"\"".to_owned())
    )
}

// ---- toml_edit paths ----------------------------------------------------------------

fn edit_table<'a>(doc: &'a mut DocumentMut, parts: &[&str]) -> Option<&'a mut Table> {
    let mut t = doc.as_table_mut();
    for p in parts {
        if !t.contains_key(p) {
            let mut n = Table::new();
            n.set_implicit(false);
            t.insert(p, Item::Table(n));
        }
        t = t.get_mut(p)?.as_table_mut()?;
    }
    Some(t)
}

fn edit_set(text: &str, path: &[&str], v: &Json) -> Result<String, String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let (leaf, parts) = path.split_last().ok_or("empty key")?;
    let t =
        edit_table(&mut doc, parts).ok_or_else(|| format!("{} is not a table", parts.join(".")))?;
    let mut nv = to_edit(v).ok_or("unsupported value")?;
    if let Some(Item::Value(old)) = t.get_mut(leaf) {
        *nv.decor_mut() = old.decor().clone();
        *old = nv;
    } else {
        t.insert(leaf, Item::Value(nv));
    }
    Ok(doc.to_string())
}

fn edit_remove(text: &str, path: &[&str]) -> Result<String, String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let (leaf, parts) = path.split_last().ok_or("empty key")?;
    let mut t = doc.as_table_mut();
    for p in parts {
        match t.get_mut(p).and_then(Item::as_table_mut) {
            Some(n) => t = n,
            None => return Ok(text.to_owned()),
        }
    }
    t.remove(leaf);
    Ok(doc.to_string())
}

/// Replaces the array of tables at `path` with `rows` (each a list of key/value pairs).
fn edit_array(text: &str, path: &[&str], rows: Vec<Vec<(&str, EValue)>>) -> Result<String, String> {
    let existing = parse_table(text)
        .ok()
        .and_then(|t| lookup(&t, path).map(|_| ()))
        .is_some();
    if !existing {
        // New array: append the block (toml_edit would print it above trailing comments).
        if rows.is_empty() {
            return Ok(text.to_owned());
        }
        let block = edit_array_doc("", path, rows)?;
        let mut out = text.to_owned();
        if !out.is_empty() {
            if !out.ends_with('\n') {
                out.push('\n');
            }
            if !out.ends_with("\n\n") {
                out.push('\n');
            }
        }
        out.push_str(&block);
        return Ok(out);
    }
    edit_array_doc(text, path, rows)
}

fn edit_array_doc(
    text: &str,
    path: &[&str],
    rows: Vec<Vec<(&str, EValue)>>,
) -> Result<String, String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let (leaf, parts) = path.split_last().ok_or("empty key")?;
    let t =
        edit_table(&mut doc, parts).ok_or_else(|| format!("{} is not a table", parts.join(".")))?;
    let old_prefix = t
        .get(leaf)
        .and_then(Item::as_array_of_tables)
        .and_then(|a| a.get(0))
        .and_then(|f| f.decor().prefix().cloned());
    t.remove(leaf);
    if rows.is_empty() {
        // Keep the comment that sat above the removed entries.
        if let Some(p) = old_prefix.as_ref().and_then(|p| p.as_str()) {
            let mut tail = doc.trailing().as_str().unwrap_or("").to_owned();
            tail.push_str(p);
            doc.set_trailing(tail);
        }
    } else {
        let mut arr = ArrayOfTables::new();
        for row in rows {
            let mut tb = Table::new();
            for (k, v) in row {
                tb.insert(k, Item::Value(v));
            }
            arr.push(tb);
        }
        if let (Some(p), Some(first)) = (old_prefix, arr.get_mut(0)) {
            first.decor_mut().set_prefix(p);
        }
        t.insert(leaf, Item::ArrayOfTables(arr));
        // `[todo]` that only holds `[[todo.status]]` stays implicit.
        if !parts.is_empty() && t.iter().all(|(_, i)| !i.is_value()) {
            t.set_implicit(true);
        }
    }
    Ok(doc.to_string())
}

// ---- applying edits -----------------------------------------------------------------

fn status_rows(list: &[TodoStatus]) -> Vec<Vec<(&'static str, EValue)>> {
    list.iter()
        .map(|s| {
            let mut row = vec![
                ("name", EValue::from(s.name.as_str())),
                (
                    "category",
                    EValue::from(match s.category {
                        TodoCategory::Open => "open",
                        TodoCategory::Active => "active",
                        TodoCategory::Done => "done",
                    }),
                ),
                ("color", EValue::from(s.color.as_str())),
            ];
            if let Some(k) = &s.key {
                row.push(("key", EValue::from(k.as_str())));
            }
            row
        })
        .collect()
}

fn bind_rows(list: &[KeyBind]) -> Vec<Vec<(&'static str, EValue)>> {
    list.iter()
        .map(|b| {
            vec![
                ("key", EValue::from(b.key.as_str())),
                ("command", EValue::from(b.command.as_str())),
            ]
        })
        .collect()
}

/// Applies `edits` to `current` (`None`: the file does not exist; the commented template
/// is the base). Returns the new text.
///
/// # Errors
/// Validation errors per field, or one file-level error when `current` is not TOML.
pub fn edit(
    file: SettingsFile,
    current: Option<&str>,
    edits: &[SettingEdit],
    ctx: &Ctx<'_>,
) -> Result<String, Vec<FieldError>> {
    let base = current.unwrap_or_else(|| template(file));
    let mut table = parse_table(base).map_err(|e| {
        vec![field(
            "",
            format!("{} has a syntax error: {e}", file_name(file)),
        )]
    })?;
    let mut text = base.to_owned();
    let mut errors = Vec::new();
    for e in edits {
        match e {
            SettingEdit::Set { key, value } => {
                let Some(d) = find(key).filter(|d| d.file == file) else {
                    errors.push(field(key, "unknown setting"));
                    continue;
                };
                let path: Vec<&str> = key.split('.').collect();
                let mut after = table.clone();
                set_path(&mut after, &path, to_toml(value));
                if let Err(m) = validate_value(&d, value, &after, ctx) {
                    errors.push(field(key, m));
                    continue;
                }
                let lit = literal(value).unwrap_or_default();
                let exists = lookup(&table, &path).is_some();
                let mut done = None;
                if !exists
                    && let Some(t) = text_set(&text, &path, &lit)
                    && parse_table(&t).is_ok_and(|p| p == after)
                {
                    done = Some(t);
                }
                let t = match done {
                    Some(t) => t,
                    None => match edit_set(&text, &path, value) {
                        Ok(t) => t,
                        Err(m) => {
                            errors.push(field(key, m));
                            continue;
                        }
                    },
                };
                text = t;
                table = after;
            }
            SettingEdit::Reset { key } => {
                let Some(d) = find(key).filter(|d| d.file == file) else {
                    errors.push(field(key, "unknown setting"));
                    continue;
                };
                let path: Vec<&str> = key.split('.').collect();
                if lookup(&table, &path).is_none() {
                    continue;
                }
                let mut after = table.clone();
                set_path(&mut after, &path, None);
                let commented = commented_default(file, &path, &d.default);
                let t = text_reset(&text, &path, &commented)
                    .filter(|t| parse_table(t).is_ok_and(|p| p == after))
                    .map_or_else(|| edit_remove(&text, &path), Ok);
                match t {
                    Ok(t) => {
                        text = t;
                        table = after;
                    }
                    Err(m) => errors.push(field(key, m)),
                }
            }
            SettingEdit::SetBinds { binds } if file == SettingsFile::Keymap => {
                let errs = validate_binds(binds);
                if !errs.is_empty() {
                    errors.extend(errs);
                    continue;
                }
                match edit_array(&text, &["bind"], bind_rows(binds)) {
                    Ok(t) => text = t,
                    Err(m) => errors.push(field("bind", m)),
                }
            }
            SettingEdit::SetStatuses { statuses } if file == SettingsFile::Notes => {
                let errs = validate_statuses(statuses);
                if !errs.is_empty() {
                    errors.extend(errs);
                    continue;
                }
                match edit_array(&text, &["todo", "status"], status_rows(statuses)) {
                    Ok(t) => text = t,
                    Err(m) => errors.push(field("todo.status", m)),
                }
            }
            SettingEdit::SetBinds { .. } | SettingEdit::SetStatuses { .. } => {
                errors.push(field("", "this edit does not apply to this file"));
            }
        }
        if errors.is_empty() {
            table = parse_table(&text).unwrap_or(table);
        }
    }
    if errors.is_empty()
        && let Err(e) = validate_text(file, &text)
    {
        errors.push(e);
    }
    if errors.is_empty() {
        Ok(text)
    } else {
        Err(errors)
    }
}

// ---- files --------------------------------------------------------------------------

/// Reads a file: its text (`None` if missing) and the hash of its bytes (of nothing
/// when missing).
///
/// # Errors
/// The file cannot be read or is not UTF-8.
pub fn read_file(path: &Path) -> Result<(Option<String>, ContentHash), String> {
    match std::fs::read(path) {
        Ok(b) => {
            let h = ContentHash::of(&b);
            String::from_utf8(b)
                .map(|t| (Some(t), h))
                .map_err(|_| "not UTF-8 text".to_owned())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((None, ContentHash::of(b""))),
        Err(e) => Err(e.to_string()),
    }
}

/// What to do to a file.
pub enum Change<'a> {
    /// Apply edits to the current content.
    Edits(&'a [SettingEdit]),
    /// Replace the whole text.
    Text(&'a str),
}

fn rejected(errors: Vec<FieldError>) -> SettingsWritten {
    SettingsWritten {
        ok: false,
        hash: None,
        stale: false,
        errors,
    }
}

/// Applies `change` to the file at `path` if it still has the hash `expect`; validates
/// before writing and writes atomically (temporary file and rename).
#[must_use]
pub fn write_file(
    path: &Path,
    file: SettingsFile,
    expect: &ContentHash,
    change: &Change<'_>,
    ctx: &Ctx<'_>,
) -> SettingsWritten {
    let (current, hash) = match read_file(path) {
        Ok(x) => x,
        Err(e) => return rejected(vec![field("", format!("{}: {e}", path.display()))]),
    };
    if hash != *expect {
        return SettingsWritten {
            ok: false,
            hash: Some(hash),
            stale: true,
            errors: vec![field(
                "",
                format!("{} changed outside Settings; reloaded", file_name(file)),
            )],
        };
    }
    let new_text = match change {
        Change::Edits(edits) => match edit(file, current.as_deref(), edits, ctx) {
            Ok(t) => t,
            Err(errors) => return rejected(errors),
        },
        Change::Text(t) => {
            if let Err(e) = validate_text(file, t) {
                return rejected(vec![e]);
            }
            (*t).to_owned()
        }
    };
    if current.as_deref() == Some(new_text.as_str()) {
        return SettingsWritten {
            ok: true,
            hash: Some(hash),
            stale: false,
            errors: Vec::new(),
        };
    }
    let io_err = |e: std::io::Error| rejected(vec![field("", format!("{}: {e}", path.display()))]);
    if let Some(dir) = path.parent()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        return io_err(e);
    }
    let tmp = path.with_file_name(format!(".{}.yantt-tmp", file_name(file)));
    if let Err(e) = std::fs::write(&tmp, new_text.as_bytes()) {
        return io_err(e);
    }
    // Last check before the swap: the file must still be what we read.
    match read_file(path) {
        Ok((_, h)) if h == hash => {}
        _ => {
            let _ = std::fs::remove_file(&tmp);
            return SettingsWritten {
                ok: false,
                hash: None,
                stale: true,
                errors: vec![field(
                    "",
                    format!("{} changed outside Settings; reloaded", file_name(file)),
                )],
            };
        }
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return io_err(e);
    }
    SettingsWritten {
        ok: true,
        hash: Some(ContentHash::of(new_text.as_bytes())),
        stale: false,
        errors: Vec::new(),
    }
}

// ---- snapshot -----------------------------------------------------------------------

fn file_state(path: &Path, file: SettingsFile, problem: Option<String>) -> SettingsFileState {
    let (exists, hash, read_problem) = match read_file(path) {
        Ok((t, h)) => (t.is_some(), h, None),
        Err(e) => (true, ContentHash::of(b""), Some(e)),
    };
    SettingsFileState {
        file,
        path: path.display().to_string(),
        exists,
        hash,
        problem: problem.or(read_problem),
    }
}

/// What the Settings view needs: the schema, the values found in the files, the
/// hashes, and the lists.
#[must_use]
pub fn snapshot(
    dir: &Path,
    vault: Option<&Path>,
    cfg: &crate::ConfigSnapshot,
    theme_override: Option<String>,
) -> SettingsSnapshot {
    let schema = schema();
    let mut files = Vec::new();
    let mut values = Vec::new();
    let mut tables: Vec<(SettingsFile, Option<toml::Table>)> = Vec::new();
    for file in [
        SettingsFile::Config,
        SettingsFile::Keymap,
        SettingsFile::Notes,
    ] {
        let path = match (file, vault) {
            (SettingsFile::Notes, None) => {
                files.push(SettingsFileState {
                    file,
                    path: String::new(),
                    exists: false,
                    hash: ContentHash::of(b""),
                    problem: Some("Open a notes folder to edit its settings".to_owned()),
                });
                tables.push((file, None));
                continue;
            }
            (SettingsFile::Notes, Some(v)) => v.join(notes::NOTES_FILE),
            (SettingsFile::Config, _) => dir.join(crate::CONFIG_FILE),
            _ => dir.join(crate::KEYMAP_FILE),
        };
        let (text, _) = read_file(&path).unwrap_or((None, ContentHash::of(b"")));
        let parsed = text
            .as_deref()
            .map_or_else(|| Ok(toml::Table::new()), parse_table);
        let problem = parsed.as_ref().err().map(|e| format!("syntax error: {e}"));
        tables.push((file, parsed.ok()));
        files.push(file_state(&path, file, problem));
    }
    files.push(file_state(
        &dir.join(crate::USER_CSS_FILE),
        SettingsFile::UserCss,
        None,
    ));
    for d in &schema {
        let table = tables
            .iter()
            .find(|(f, _)| *f == d.file)
            .and_then(|(_, t)| t.as_ref());
        let path: Vec<&str> = d.key.split('.').collect();
        let value = table
            .and_then(|t| lookup(t, &path))
            .and_then(|v| serde_json::to_value(v).ok())
            .unwrap_or(Json::Null);
        let effective = if value.is_null() {
            d.default.clone()
        } else {
            value.clone()
        };
        values.push(SettingValue {
            key: d.key.clone(),
            value,
            effective,
        });
    }
    let (statuses, statuses_explicit) = vault.map_or_else(
        || (yantt_core_types::TodoSettings::default().statuses, false),
        |v| {
            let loaded = notes::load(v).unwrap_or_default();
            let explicit = tables
                .iter()
                .find(|(f, _)| *f == SettingsFile::Notes)
                .and_then(|(_, t)| t.as_ref())
                .and_then(|t| lookup(t, &["todo", "status"]))
                .is_some();
            (loaded.todo.statuses, explicit)
        },
    );
    let mut lint: Vec<LintRow> = cfg
        .config
        .lint
        .rules
        .iter()
        .map(|r| LintRow {
            kind: "rule".to_owned(),
            name: r.name.clone(),
            detail: r.pattern.clone(),
            severity: Some(
                match r.severity {
                    crate::lint::RuleSeverity::Error => "error",
                    crate::lint::RuleSeverity::Warning => "warning",
                    crate::lint::RuleSeverity::Info => "info",
                    crate::lint::RuleSeverity::Hint => "hint",
                }
                .to_owned(),
            ),
        })
        .collect();
    lint.extend(cfg.config.lint.tools.iter().map(|t| {
        LintRow {
            kind: "tool".to_owned(),
            name: t.name.clone(),
            detail: t
                .command
                .clone()
                .or_else(|| t.url.clone())
                .unwrap_or_default(),
            severity: t.disabled.clone(),
        }
    }));
    SettingsSnapshot {
        schema,
        values,
        files,
        statuses,
        statuses_explicit,
        binds: cfg.keymap.bind.clone(),
        commands: cfg
            .config
            .commands
            .iter()
            .map(|c| UserCommandRow {
                name: c.name.clone(),
                run: c.run.clone(),
                key: c.key.clone(),
                output: c.output,
            })
            .collect(),
        lint,
        theme_override,
        vault: vault.map(|v| v.display().to_string()),
        warnings: cfg.warnings.clone(),
    }
}

/// Ids of the themes of a snapshot, for [`Ctx`].
#[must_use]
pub fn theme_ids(cfg: &crate::ConfigSnapshot) -> ThemeIds {
    cfg.themes.iter().map(|t| t.id.clone()).collect()
}

#[cfg(test)]
mod tests;
